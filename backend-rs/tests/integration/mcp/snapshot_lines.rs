//! What a pushed snapshot says of its lines (#1264): a sector, a country, a tier and a logo.
//! They are written for a line no market quotes, counted and left out for a listed one, and
//! the member's own classification wins.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use picsou::testing::{Client, TestApp};
use reqwest::StatusCode;
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::snapshot_hook::{d, envelope, push};

const LISTED: &str = "FR0019990001";
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

struct Fixture {
    app: TestApp,
    alice: Client,
    key: String,
}

async fn fixture() -> Fixture {
    let app = TestApp::with_admin().await;
    let (user_id, _) = app.create_member("alice", "password-1234").await;
    let key = app.create_access_key(user_id, &["accounts:write"]).await;
    let alice = app.login("alice", "password-1234").await;
    Fixture { app, alice, key }
}

/// A square PNG of one colour, in base64 as a snapshot sends it.
fn logo(side: u32, shade: u8) -> String {
    let image = image::RgbaImage::from_pixel(side, side, image::Rgba([shade, 120, 200, 255]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    STANDARD.encode(bytes)
}

/// A portfolio worth 3000: a deal no market quotes, worth 1000, and a listed line worth 2000.
/// `said` is what the snapshot says of each.
fn portfolio(said_of_the_deal: Value, said_of_the_listed_line: Value) -> Value {
    let mut deal =
        json!({"id": "deal-1", "name": "Acme Robotics", "quantity": "10", "value": "1000.00"});
    let mut listed = json!({"id": "line-2", "name": "Northwind Energy", "isin": LISTED,
        "quantity": "20", "value": "2000.00"});
    for (line, said) in [
        (&mut deal, said_of_the_deal),
        (&mut listed, said_of_the_listed_line),
    ] {
        line.as_object_mut()
            .unwrap()
            .extend(said.as_object().unwrap().clone());
    }
    envelope(json!([{
        "id": "portfolio", "name": "My Club portfolio", "type": "BROKERAGE", "currency": "EUR",
        "balance": "3000.00", "holdings": [deal, listed],
    }]))
}

/// The code the deal is stored under: its account's own.
async fn deal_code(app: &TestApp, account_id: i64) -> String {
    picsou::db::query_scalar(
        "SELECT ticker FROM account_holding WHERE account_id = $1 AND ticker LIKE 'UNLISTED-%'",
    )
    .bind(account_id)
    .fetch_one(&app.state.db)
    .await
    .unwrap()
}

/// A slice of a stored profile: its kind, its key and its weight.
type Slice = (String, String, Decimal);
/// A stored profile: its sector, its country and its slices.
type Profile = (Option<String>, Option<String>, Vec<Slice>);
/// A stored logo: its light image and its dark one.
type StoredLogo = (Option<Vec<u8>>, Option<Vec<u8>>);

/// The keys of a stored profile, and its slices of each kind in the order they were sent.
async fn profile(app: &TestApp, ticker: &str) -> Option<Profile> {
    let row: Option<(i64, Option<String>, Option<String>)> = picsou::db::query_as(
        "SELECT id, sector_key, country_key FROM security_profile WHERE ticker = $1",
    )
    .bind(ticker)
    .fetch_optional(&app.state.db)
    .await
    .unwrap();
    let (id, sector, country) = row?;
    let slices = picsou::db::query_as(
        "SELECT kind, label, percent FROM security_composition_slice WHERE profile_id = $1 \
         ORDER BY kind, id",
    )
    .bind(id)
    .fetch_all(&app.state.db)
    .await
    .unwrap();
    Some((sector, country, slices))
}

async fn stored_logo(app: &TestApp, ticker: &str) -> Option<StoredLogo> {
    picsou::db::query_as("SELECT image, image_dark FROM instrument_logo WHERE ticker = $1")
        .bind(ticker)
        .fetch_optional(&app.state.db)
        .await
        .unwrap()
}

/// The sector slices of the member's diversification, by their key.
async fn sectors(client: &Client) -> Vec<String> {
    let body = client
        .get("/api/analysis/diversification")
        .send()
        .await
        .json();
    body["sectors"]["slices"]
        .as_array()
        .expect("slices")
        .iter()
        .map(|slice| slice["label"].as_str().unwrap().to_owned())
        .collect()
}

fn slice(kind: &str, label: &str, percent: &str) -> Slice {
    (kind.to_owned(), label.to_owned(), d(percent))
}

#[tokio::test]
async fn a_line_no_market_quotes_takes_what_its_source_says_and_a_listed_one_does_not() {
    let f = fixture().await;
    let light = logo(64, 10);
    let dark = logo(64, 240);
    let said = json!({
        "wealthTier": "EQUITY", "sector": "technology", "logo": light, "logoDark": dark,
        "countries": [{"key": "FR", "weight": "70"}, {"key": "DE", "weight": "30"}],
    });
    let of_the_listed = json!({"sector": "energy", "country": "FR", "logo": light});
    let (status, answer) = push(&f.app, &f.key, &portfolio(said, of_the_listed.clone())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let account = &answer["accounts"][0];
    let id = account["accountId"].as_i64().unwrap();
    assert_eq!(
        account["classified"],
        json!({"stored": 1, "skippedListed": 1})
    );
    assert_eq!(
        account["logos"],
        json!({"stored": 1, "unchanged": 0, "skippedListed": 1})
    );

    let code = deal_code(&f.app, id).await;
    assert_eq!(
        profile(&f.app, &code).await,
        Some((
            Some("technology".to_owned()),
            None,
            vec![slice("COUNTRY", "FR", "70"), slice("COUNTRY", "DE", "30")]
        ))
    );
    let (image, image_dark) = stored_logo(&f.app, &code).await.expect("a logo");
    for bytes in [image.unwrap(), image_dark.unwrap()] {
        assert!(bytes.starts_with(&PNG_SIGNATURE));
    }
    let tier: Option<String> = picsou::db::query_scalar(
        "SELECT provider_wealth_tier FROM account_holding WHERE account_id = $1 AND ticker = $2",
    )
    .bind(id)
    .bind(&code)
    .fetch_one(&f.app.state.db)
    .await
    .unwrap();
    assert_eq!(tier.as_deref(), Some("EQUITY"));
    // The listed instrument is every member's: nothing a source says of it is written.
    let listed = profile(&f.app, LISTED).await;
    assert!(listed.is_none_or(|(sector, country, slices)| {
        sector.is_none() && country.is_none() && slices.is_empty()
    }));
    let of_the_listed_line = stored_logo(&f.app, LISTED).await;
    assert!(of_the_listed_line.is_none_or(|(image, _)| image.is_none()));

    // The analysis reads it, and the logo is served as a PNG.
    assert!(sectors(&f.alice).await.contains(&"technology".to_owned()));
    let served = f
        .alice
        .get(&format!("/api/instrument-logos/{code}?variant=dark"))
        .send()
        .await;
    assert_eq!(served.status, StatusCode::OK);
    assert_eq!(served.header("content-type"), Some("image/png"));
    assert!(served.body.starts_with(&PNG_SIGNATURE));

    // What the member classifies themselves wins over the source.
    let typed = f
        .alice
        .put(&format!(
            "/api/accounts/{id}/holdings/{code}/classification"
        ))
        .json(&json!({"sectorKey": "energy"}))
        .send()
        .await;
    assert!(typed.status.is_success(), "{}", typed.text());
    let filed = sectors(&f.alice).await;
    assert!(filed.contains(&"energy".to_owned()), "{filed:?}");
    assert!(!filed.contains(&"technology".to_owned()), "{filed:?}");

    // The source says another sector, nothing of the country and sends no logo: the country
    // and the logo stay, since absent never erases.
    let (_, answer) = push(
        &f.app,
        &f.key,
        &portfolio(json!({"sector": "healthcare"}), json!({})),
    )
    .await;
    let account = &answer["accounts"][0];
    assert_eq!(
        account["classified"],
        json!({"stored": 1, "skippedListed": 0})
    );
    assert_eq!(account["logos"], Value::Null);
    assert_eq!(
        profile(&f.app, &code).await,
        Some((
            Some("healthcare".to_owned()),
            None,
            vec![slice("COUNTRY", "FR", "70"), slice("COUNTRY", "DE", "30")]
        ))
    );
    assert!(stored_logo(&f.app, &code).await.is_some());
    // And the member's own sector still wins.
    assert!(sectors(&f.alice).await.contains(&"energy".to_owned()));

    // A breakdown replaces the key of its axis, and one key replaces a breakdown. The same
    // logo sent again is known as unchanged.
    let said = json!({
        "sectors": [{"key": "technology", "weight": "60"}, {"key": "other", "weight": "40"}],
        "country": "XU", "logo": light, "logoDark": dark,
    });
    let (status, answer) = push(&f.app, &f.key, &portfolio(said, json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer["accounts"][0]["logos"],
        json!({"stored": 0, "unchanged": 1, "skippedListed": 0})
    );
    assert_eq!(
        profile(&f.app, &code).await,
        Some((
            None,
            Some("XU".to_owned()),
            vec![
                slice("SECTOR", "technology", "60"),
                slice("SECTOR", "other", "40")
            ]
        ))
    );
}

#[tokio::test]
async fn what_a_line_says_outside_the_contract_names_its_field() {
    let f = fixture().await;
    let share = |key: &str, weight: &str| json!({"key": key, "weight": weight});
    let path = "snapshot.accounts[0].holdings[0]";
    // What an image may be instead of a small PNG.
    let svg = STANDARD.encode(br#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"/>"#);
    let jpeg = STANDARD.encode([0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F']);
    let truncated = {
        // Pixels that do not compress to a few bytes, so half the file is half the image.
        let varied = image::RgbaImage::from_fn(64, 64, |x, y| {
            image::Rgba([(x * 7 + y * 13) as u8, (x * y) as u8, (x ^ y) as u8, 255])
        });
        let mut whole = Vec::new();
        image::DynamicImage::ImageRgba8(varied)
            .write_to(
                &mut std::io::Cursor::new(&mut whole),
                image::ImageFormat::Png,
            )
            .unwrap();
        STANDARD.encode(&whole[..whole.len() / 2])
    };
    let cases = [
        (
            json!({"wealthTier": "GROWTH"}),
            "wealthTier",
            "must be one of",
        ),
        (json!({"sector": "software"}), "sector", "must be one of"),
        (json!({"country": "fr"}), "country", "two capitals"),
        (
            json!({"sector": "energy", "sectors": [share("energy", "100")]}),
            "sector",
            "stated once",
        ),
        (
            json!({"country": "FR", "countries": [share("FR", "100")]}),
            "country",
            "stated once",
        ),
        (json!({"sectors": []}), "sectors", "1 to 20 shares"),
        (
            json!({"sectors": [share("software", "100")]}),
            "sectors[0].key",
            "this axis reads",
        ),
        (
            json!({"countries": [share("France", "100")]}),
            "countries[0].key",
            "this axis reads",
        ),
        (
            json!({"sectors": [share("energy", "50"), share("energy", "50")]}),
            "sectors[1].key",
            "once",
        ),
        (
            json!({"sectors": [share("energy", "0")]}),
            "sectors[0].weight",
            "share in percent",
        ),
        (
            json!({"sectors": [share("energy", "100.5")]}),
            "sectors[0].weight",
            "share in percent",
        ),
        (
            json!({"sectors": [share("energy", "1.0005")]}),
            "sectors[0].weight",
            "share in percent",
        ),
        (
            json!({"sectors": [share("energy", "60"), share("utilities", "41.5")]}),
            "sectors",
            "101 at most",
        ),
        (json!({"logo": svg}), "logo", "PNG image"),
        (json!({"logo": jpeg}), "logo", "PNG image"),
        (json!({"logo": truncated}), "logo", "can be read"),
        (
            json!({"logo": "https://example.org/logo.png"}),
            "logo",
            "base64",
        ),
        (json!({"logo": logo(300, 10)}), "logo", "pixels a side"),
        (json!({"logo": logo(16, 10)}), "logo", "pixels a side"),
        (json!({"logo": "A".repeat(70_000)}), "logo", "at most 48 KB"),
        (
            json!({"logoDark": logo(64, 10)}),
            "logoDark",
            "only read with logo",
        ),
        (
            json!({"logoUrl": "https://example.org/logo.png"}),
            "logoUrl",
            "unknown field",
        ),
    ];
    for (said, field, word) in cases {
        let (status, answer) = push(&f.app, &f.key, &portfolio(said, json!({}))).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field}: {answer}"
        );
        let message = answer["errors"][format!("{path}.{field}")]
            .as_str()
            .unwrap_or_default();
        assert!(message.contains(word), "{field}: {answer}");
    }
}
