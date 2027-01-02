//! What the reader takes from La Première Brique's HTML pages. A tag's attributes are read with
//! their quotes: Stimulus writes `data-action="click->menu#open"`, whose `>` ends no tag.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::native_sidecars::common::unescape_html;

const ATTRS: &str = r#"(?:[^>"']|"[^"]*"|'[^']*')*"#;

static HIDDEN: LazyLock<Regex> = LazyLock::new(|| regex(r"<!--.*?-->|<script\b.*?</script\s*>"));
static TAG: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"<(?P<close>/?)(?P<name>[a-z][\w-]*)(?P<attrs>{ATTRS})>"
    ))
});
static LINK: LazyLock<Regex> =
    LazyLock::new(|| regex(&format!(r"<a\b(?P<attrs>{ATTRS})>(?P<body>.*?)</a\s*>")));
static FORM: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"<form\b(?P<attrs>{ATTRS})>(?P<body>.*?)</form\s*>"
    ))
});
static ATTR: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"([\w:@.-]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+)))?"#));

fn regex(pattern: &str) -> Regex {
    Regex::new(&format!("(?is){pattern}")).expect("static regex")
}

fn attributes(raw: &str) -> HashMap<String, String> {
    ATTR.captures_iter(raw)
        .map(|found| {
            let value = (2..=4)
                .find_map(|i| found.get(i))
                .map(|m| unescape_html(m.as_str()))
                .unwrap_or_default();
            (found[1].to_ascii_lowercase(), value)
        })
        .collect()
}

/// A page without its comments and scripts.
pub struct Page(String);

impl Page {
    pub fn new(html: &str) -> Self {
        Self(HIDDEN.replace_all(html, " ").into_owned())
    }

    /// The first tag `matches` accepts, by its name and attributes.
    fn tag(
        &self,
        matches: impl Fn(&str, &HashMap<String, String>) -> bool,
    ) -> Option<HashMap<String, String>> {
        TAG.captures_iter(&self.0)
            .filter(|found| found["close"].is_empty())
            .map(|found| {
                (
                    found["name"].to_ascii_lowercase(),
                    attributes(&found["attrs"]),
                )
            })
            .find(|(name, attrs)| matches(name, attrs))
            .map(|(_, attrs)| attrs)
    }

    /// Rails' token, sent back with every request that writes.
    pub fn csrf_token(&self) -> Option<String> {
        self.tag(|name, attrs| {
            name == "meta" && attrs.get("name").is_some_and(|n| n == "csrf-token")
        })?
        .remove("content")
        .filter(|token| !token.is_empty())
    }

    /// The member's id on the export button, which the page's script subscribes with.
    pub fn profile_id(&self) -> Option<String> {
        self.tag(|_, attrs| attrs.get("id").is_some_and(|id| id == "export-button"))?
            .remove("data-profile-id")
            .filter(|id| !id.is_empty())
    }

    /// The text of the dashboard's link to the wallet, which shows its balance.
    pub fn wallet_link(&self) -> Option<String> {
        LINK.captures_iter(&self.0)
            .filter(|found| {
                attributes(&found["attrs"])
                    .get("href")
                    .is_some_and(|href| href.ends_with("/mon-compte/portefeuille"))
            })
            .map(|found| text(&found["body"]))
            .find(|text| text.contains("Solde"))
    }

    /// The fields of the form posting to `action`, as a browser would send them untouched.
    pub fn form_fields(&self, action: &str) -> Option<Vec<(String, String)>> {
        FORM.captures_iter(&self.0)
            .find(|found| {
                attributes(&found["attrs"])
                    .get("action")
                    .is_some_and(|a| a.ends_with(action))
            })
            .map(|found| fields(&found["body"]))
    }
}

/// The text of a fragment on one line, a space in place of each tag: an amount may be cut by some
/// the browser shows nothing of.
fn text(fragment: &str) -> String {
    unescape_html(&TAG.replace_all(fragment, " "))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn fields(body: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    // The list being read: its name and the option chosen, the first one by default.
    let mut select: Option<(String, Option<String>)> = None;
    for found in TAG.captures_iter(body) {
        let tag = found["name"].to_ascii_lowercase();
        if !found["close"].is_empty() {
            if tag == "select"
                && let Some((name, Some(value))) = select.take()
            {
                fields.push((name, value));
            }
            continue;
        }
        let mut attrs = attributes(&found["attrs"]);
        if attrs.contains_key("disabled") {
            continue;
        }
        let name = attrs.remove("name").filter(|name| !name.is_empty());
        let value = attrs.remove("value");
        match (tag.as_str(), name) {
            ("input", Some(name)) => {
                let kind = attrs.get("type").map(|t| t.to_ascii_lowercase());
                match kind.as_deref() {
                    Some("submit" | "button" | "reset" | "image" | "file") => {}
                    Some("checkbox" | "radio") if !attrs.contains_key("checked") => {}
                    Some("checkbox" | "radio") => {
                        fields.push((name, value.unwrap_or_else(|| "on".to_owned())));
                    }
                    _ => fields.push((name, value.unwrap_or_default())),
                }
            }
            ("select", Some(name)) => select = Some((name, None)),
            ("option", _) => {
                if let Some((_, chosen)) = &mut select
                    && (chosen.is_none() || attrs.contains_key("selected"))
                {
                    *chosen = Some(value.unwrap_or_default());
                }
            }
            _ => {}
        }
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_sidecars::premiere_brique::export::parse_wallet_balance;

    #[test]
    fn a_page_gives_its_token_profile_and_balance() {
        let page = Page::new(
            r#"<meta name="csrf-param" content="authenticity_token" />
            <meta name="csrf-token" content="token&amp;1" />
            <!-- <a href="/fr/mon-compte/portefeuille">Solde 9,99 €</a> -->
            <a href="/fr/mon-compte/portefeuille">Mon portefeuille</a>
            <a data-action="click->menu#open" href="/fr/mon-compte/portefeuille">
              <span data-action='mouseenter->tip#show'>Solde</span> <b>1&nbsp;234,56&nbsp;&euro;</b>
            </a>
            <a id="export-button" data-remote="true" data-profile-id="42" href="/x">Exporter</a>"#,
        );
        assert_eq!(page.csrf_token().as_deref(), Some("token&1"));
        assert_eq!(page.profile_id().as_deref(), Some("42"));
        assert_eq!(page.wallet_link().as_deref(), Some("Solde 1 234,56 €"));
    }

    /// Whatever tags the balance is split over, it is read whole.
    #[test]
    fn a_balance_split_over_tags_is_read_whole() {
        for link in [
            "Solde <b>1 234</b><small>,56 €</small>",
            "Solde <mark>1&nbsp;<u>234</u></mark><SUP class='c'>,56</SUP> €",
            "<div>Solde</div><div>1 234</div><div>,</div><div>56</div><div>€</div>",
            "Solde<br>1 234, 56 €",
            "Solde 1 234,<i>5</i><i>6</i> €",
            "Solde 1.<font>234</font>,56<!-- cents --> €",
        ] {
            let page = Page::new(&format!(
                r#"<a href="/fr/mon-compte/portefeuille">{link}</a>"#
            ));
            let shown = page.wallet_link().expect("a link");
            let balance = parse_wallet_balance(&shown).map(|b| b.to_string());
            assert_eq!(balance.as_deref(), Ok("1234.56"), "{link}");
        }
    }

    #[test]
    fn a_page_without_them_gives_nothing() {
        let page = Page::new("<html><a href='/fr'>Solde</a></html>");
        assert_eq!(page.csrf_token(), None);
        assert_eq!(page.profile_id(), None);
        assert_eq!(page.wallet_link(), None);
        assert_eq!(page.form_fields("/portefeuille/exports"), None);
    }

    #[test]
    fn a_form_sends_what_a_browser_would() {
        let page = Page::new(
            r#"<form action="/fr/autre"><input name="other" value="1"></form>
            <form data-action="submit->export#start" action="/fr/mon-compte/portefeuille/exports" method="post">
              <input type="hidden" name="authenticity_token" value="abc">
              <input type="checkbox" name="fees" value="1" checked>
              <input type="checkbox" name="ignored" value="1">
              <input type="text" name="off" value="1" disabled>
              <select name="period"><option value="all">Tout</option><option value="year" selected>Année</option></select>
              <select name="format"><option value="xlsx">Excel</option><option value="csv">CSV</option></select>
              <input type="submit" name="commit" value="Exporter">
            </form>"#,
        );
        let fields = page.form_fields("/portefeuille/exports").expect("the form");
        let fields: Vec<(&str, &str)> = fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            fields,
            [
                ("authenticity_token", "abc"),
                ("fees", "1"),
                ("period", "year"),
                ("format", "xlsx"),
            ]
        );
    }
}
