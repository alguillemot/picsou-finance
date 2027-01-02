//! La Première Brique builds an export after answering the request, then pushes its link over
//! ActionCable, Rails' WebSocket protocol, once and only to those already listening.

use std::time::Duration;

use futures::{SinkExt, StreamExt};
use http::{StatusCode, header};
use serde_json::{Value, json};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};
use url::Url;

use super::{checked, expired, format_changed, unavailable};
use crate::native_sidecars::NativeSidecarError;

const PROTOCOL: &str = "actioncable-v1-json";
const CHANNEL: &str = "ExportChannel";
/// The messages are a few hundred bytes.
const MAX_MESSAGE_BYTES: usize = 256 * 1024;

/// What LPB answers to an export request.
#[derive(Debug, PartialEq, Eq)]
pub enum Export {
    /// The file's address, still to be checked.
    Ready(String),
    /// There is nothing to export yet.
    Empty,
}

/// A frame, as far as an export goes.
#[derive(Debug, PartialEq, Eq)]
enum Frame {
    Confirmed,
    Rejected,
    /// The server ends the connection; true when it did not recognise the member.
    Closing(bool),
    Export(Export),
    ExportFailed,
    Other,
}

impl Frame {
    fn read(text: &str) -> Self {
        let Ok(frame) = serde_json::from_str::<Value>(text) else {
            return Self::Other;
        };
        let kind = frame["type"].as_str();
        if kind == Some("disconnect") {
            return Self::Closing(frame["reason"].as_str() == Some("unauthorized"));
        }
        let on_exports = frame["identifier"]
            .as_str()
            .and_then(|id| serde_json::from_str::<Value>(id).ok())
            .is_some_and(|id| id["channel"].as_str() == Some(CHANNEL));
        if !on_exports {
            return Self::Other;
        }
        match kind {
            Some("confirm_subscription") => return Self::Confirmed,
            Some("reject_subscription") => return Self::Rejected,
            _ => {}
        }
        let message = &frame["message"];
        if let Some(url) = message["export_url"].as_str() {
            return Self::Export(Export::Ready(url.to_owned()));
        }
        match message["status"].as_str() {
            Some("empty") => Self::Export(Export::Empty),
            Some(_) => Self::ExportFailed,
            None => Self::Other,
        }
    }
}

/// A connection listening for the member's exports.
pub struct Listener {
    socket: WebSocketStream<reqwest::Upgraded>,
}

impl Listener {
    /// Connects and subscribes; returns once LPB confirmed, so nothing it pushes next is missed.
    /// `http` is the pages' client: the channel takes the same cookies and the same proxy.
    pub async fn subscribe(
        http: &reqwest::Client,
        cable: &Url,
        profile_id: &str,
        timeout: Duration,
    ) -> Result<Self, NativeSidecarError> {
        tokio::time::timeout(timeout, Self::connect(http, cable, profile_id))
            .await
            .map_err(|_| {
                tracing::warn!("La Première Brique export channel not confirmed in time");
                unavailable()
            })?
    }

    async fn connect(
        http: &reqwest::Client,
        cable: &Url,
        profile_id: &str,
    ) -> Result<Self, NativeSidecarError> {
        let key = generate_key();
        let response = http
            .get(cable.clone())
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header(header::SEC_WEBSOCKET_VERSION, "13")
            .header(header::SEC_WEBSOCKET_KEY, &key)
            .header(header::SEC_WEBSOCKET_PROTOCOL, PROTOCOL)
            .header(header::ORIGIN, cable.origin().ascii_serialization())
            .send()
            .await
            .map_err(|e| NativeSidecarError::request_failed(&e))?;
        let switched = response.status() == StatusCode::SWITCHING_PROTOCOLS;
        if !switched {
            // Refused as a page is: signed out, challenged, limited, down.
            checked(cable, cable, &response)?;
        }
        let accepted = switched
            && response
                .headers()
                .get(header::SEC_WEBSOCKET_ACCEPT)
                .is_some_and(|accept| {
                    accept.as_bytes() == derive_accept_key(key.as_bytes()).as_bytes()
                });
        if !accepted {
            tracing::warn!(
                "La Première Brique export channel refused the connection (status={})",
                response.status().as_u16()
            );
            return Err(unavailable());
        }
        let connection = response
            .upgrade()
            .await
            .map_err(|e| NativeSidecarError::request_failed(&e))?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        let socket = WebSocketStream::from_raw_socket(connection, Role::Client, Some(config)).await;
        let mut listener = Self { socket };
        let subscribe = json!({ "command": "subscribe", "identifier": identifier(profile_id) });
        listener
            .socket
            .send(Message::Text(Utf8Bytes::from(subscribe.to_string())))
            .await
            .map_err(|_| unavailable())?;
        loop {
            match listener.next().await? {
                Frame::Confirmed => return Ok(listener),
                Frame::Rejected => {
                    tracing::warn!("La Première Brique refused the export subscription");
                    return Err(format_changed());
                }
                Frame::Closing(true) => return Err(expired()),
                Frame::Closing(false) => return Err(unavailable()),
                _ => {}
            }
        }
    }

    /// The answer to the export asked for since the subscription.
    pub async fn export(mut self, timeout: Duration) -> Result<Export, NativeSidecarError> {
        let answer = async {
            loop {
                match self.next().await? {
                    Frame::Export(export) => return Ok(export),
                    Frame::ExportFailed => {
                        tracing::warn!("La Première Brique could not build the export");
                        return Err(unavailable());
                    }
                    Frame::Closing(true) => return Err(expired()),
                    Frame::Closing(false) => return Err(unavailable()),
                    _ => {}
                }
            }
        };
        tokio::time::timeout(timeout, answer).await.map_err(|_| {
            tracing::warn!("La Première Brique export never arrived");
            NativeSidecarError::new(StatusCode::BAD_GATEWAY, "UPSTREAM_UNAVAILABLE")
        })?
    }

    async fn next(&mut self) -> Result<Frame, NativeSidecarError> {
        loop {
            match self.socket.next().await {
                Some(Ok(Message::Text(text))) => return Ok(Frame::read(&text)),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(unavailable()),
                Some(Ok(_)) => {}
            }
        }
    }
}

/// The subscription the page's script asks for. jQuery's `data()` hands it a numeric id as a
/// number.
fn identifier(profile_id: &str) -> String {
    let id = match profile_id.parse::<u64>() {
        Ok(number) if number.to_string() == profile_id => json!(number),
        _ => json!(profile_id),
    };
    json!({ "channel": CHANNEL, "profile_id": id }).to_string()
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    use super::*;

    /// Whatever answers without having read the key is not a WebSocket server, even if what it
    /// sends next looks like one.
    #[tokio::test]
    async fn a_connection_accepted_without_the_key_is_refused() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cable = format!("http://{}/cable", server.local_addr().unwrap());
        tokio::spawn(async move {
            let (connection, _) = server.accept().await.unwrap();
            let mut connection = BufReader::new(connection);
            let mut line = String::new();
            while connection.read_line(&mut line).await.unwrap() > 2 {
                line.clear();
            }
            let confirmation =
                json!({ "type": "confirm_subscription", "identifier": identifier("42") });
            let confirmation = confirmation.to_string();
            let mut answer = b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\n\
                Upgrade: websocket\r\nSec-WebSocket-Accept: another\r\n\r\n"
                .to_vec();
            answer.extend([0x81, u8::try_from(confirmation.len()).unwrap()]);
            answer.extend(confirmation.as_bytes());
            connection.write_all(&answer).await.unwrap();
            let _ = connection.read_line(&mut line).await;
        });

        let http = reqwest::Client::new();
        let cable = Url::parse(&cable).unwrap();
        let opened = Listener::subscribe(&http, &cable, "42", Duration::from_secs(5)).await;

        assert_eq!(opened.err().unwrap().detail, "UPSTREAM_UNAVAILABLE");
    }

    /// A member behind a proxy reaches the channel the way they reach the pages.
    #[tokio::test]
    async fn the_channel_goes_through_the_proxy_of_the_pages() {
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", proxy.local_addr().unwrap());
        let http = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(address).unwrap())
            .build()
            .unwrap();
        let asked = tokio::spawn(async move {
            let (connection, _) = proxy.accept().await.unwrap();
            let mut line = String::new();
            let mut connection = BufReader::new(connection);
            connection.read_line(&mut line).await.unwrap();
            line
        });

        let cable = Url::parse("https://lpb.test/cable").unwrap();
        let refused = Listener::subscribe(&http, &cable, "42", Duration::from_secs(5)).await;

        assert!(refused.is_err());
        assert_eq!(asked.await.unwrap(), "CONNECT lpb.test:443 HTTP/1.1\r\n");
    }

    fn frame(value: Value) -> Frame {
        Frame::read(&value.to_string())
    }

    #[test]
    fn the_subscription_names_the_member_as_the_page_does() {
        assert_eq!(
            identifier("42"),
            r#"{"channel":"ExportChannel","profile_id":42}"#
        );
        assert_eq!(
            identifier("007"),
            r#"{"channel":"ExportChannel","profile_id":"007"}"#
        );
    }

    #[test]
    fn frames_are_told_apart() {
        let id = identifier("42");
        assert_eq!(
            frame(json!({ "type": "confirm_subscription", "identifier": id })),
            Frame::Confirmed
        );
        assert_eq!(
            frame(json!({ "type": "reject_subscription", "identifier": id })),
            Frame::Rejected
        );
        assert_eq!(frame(json!({ "type": "ping", "message": 1 })), Frame::Other);
        assert_eq!(
            frame(json!({ "type": "disconnect", "reason": "unauthorized" })),
            Frame::Closing(true)
        );
        assert_eq!(
            frame(
                json!({ "identifier": id, "message": { "status": "success", "export_url": "u" } })
            ),
            Frame::Export(Export::Ready("u".to_owned()))
        );
        assert_eq!(
            frame(json!({ "identifier": id, "message": { "status": "empty" } })),
            Frame::Export(Export::Empty)
        );
        assert_eq!(
            frame(json!({ "identifier": id, "message": { "status": "error" } })),
            Frame::ExportFailed
        );
        // Another channel's message is not an export's, whatever it holds.
        let other = json!({ "channel": "NotificationsChannel" }).to_string();
        assert_eq!(
            frame(json!({ "identifier": other, "message": { "status": "empty" } })),
            Frame::Other
        );
    }
}
