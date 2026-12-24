//! Reading account identifiers from the files in a Twitter (X) archive.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

const PREFIX: &str = "window.YTD.following.part";

#[derive(Debug, Deserialize)]
struct Entry {
    following: Following,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Following {
    account_id: String,
}

/// Read the account identifiers from one `following` file.
pub fn read_following(path: &Path) -> Result<Vec<String>> {
    let content =
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    parse_following(&content).with_context(|| format!("could not parse {}", path.display()))
}

/// Parse the content of a `following` file.
///
/// Archives assign the data to a variable, `window.YTD.following.part0 = [...]`,
/// and split large lists over several files with increasing part numbers.
pub fn parse_following(content: &str) -> Result<Vec<String>> {
    let content = content.trim_start_matches('\u{feff}').trim();
    let json = if content.starts_with('[') {
        content
    } else {
        content
            .strip_prefix(PREFIX)
            .and_then(|rest| rest.split_once('='))
            .filter(|(part, _)| part.trim_end().parse::<u32>().is_ok())
            .map(|(_, json)| json)
            .with_context(|| format!("expected the file to start with \"{PREFIX}0 = \""))?
    };
    let entries: Vec<Entry> = serde_json::from_str(json.trim().trim_end_matches(';'))?;
    Ok(entries
        .into_iter()
        .map(|entry| entry.following.account_id)
        .collect())
}

/// Check that every identifier is numeric and drop duplicates, keeping the order.
pub fn clean_ids(ids: Vec<String>) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    let mut cleaned = Vec::new();
    for id in ids {
        let id = id.trim();
        if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
            bail!("\"{id}\" is not an account identifier (expected only digits)");
        }
        if seen.insert(id.to_owned()) {
            cleaned.push(id.to_owned());
        }
    }
    if cleaned.is_empty() {
        bail!("there are no account identifiers to process");
    }
    Ok(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = r#"[{"following": {"accountId": "42", "userLink": "x"}}]"#;

    #[test]
    fn parses_any_part_number() {
        for prefix in [
            "window.YTD.following.part0 = ",
            "window.YTD.following.part12=",
            "",
        ] {
            let ids = parse_following(&format!("{prefix}{ONE}")).unwrap();
            assert_eq!(ids, ["42"], "prefix {prefix:?}");
        }
    }
    #[test]
    fn parses_an_empty_list() {
        let ids = parse_following("window.YTD.following.part0 = [ ]").unwrap();
        assert!(ids.is_empty());
    }
    #[test]
    fn rejects_other_archive_files() {
        let error = parse_following("window.YTD.follower.part0 = []").unwrap_err();
        assert!(error.to_string().contains("window.YTD.following.part"));
    }
    #[test]
    fn rejects_empty_and_malformed_content() {
        assert!(parse_following("").is_err());
        assert!(parse_following("window.YTD.following.part0 = [{").is_err());
    }
    #[test]
    fn cleans_identifiers() {
        let ids = ["2", " 1", "2"].map(String::from).to_vec();
        assert_eq!(clean_ids(ids).unwrap(), ["2", "1"]);
        assert!(clean_ids(vec!["jack".to_owned()]).is_err());
        assert!(clean_ids(vec![]).is_err());
    }
}
