//! Looking up handles with a locally installed Chrome, Chromium or Edge.

use anyhow::{anyhow, bail, Context, Result};
use chromiumoxide::browser::{Browser as Chrome, BrowserConfig};
use chromiumoxide::Page;
use futures::StreamExt;
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use url::Url;

/// The page that redirects from an account identifier to a handle.
pub const INTENT_URL: &str = "https://twitter.com/intent/user";

const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const PAGE_STATE: &str = r#"[
    location.href,
    document.querySelector('div[data-testid="IntentLoginSheet_Login_Sheet"]') !== null
]"#;

#[derive(Clone, Debug)]
pub struct Options {
    /// The browser to run. It is detected when this is empty.
    pub executable: Option<PathBuf>,
    pub intent_url: String,
    /// How long one lookup may take.
    pub timeout: Duration,
    /// Chrome cannot use its sandbox as root, which is common in containers.
    pub sandbox: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            executable: None,
            intent_url: INTENT_URL.to_owned(),
            timeout: Duration::from_secs(30),
            sandbox: true,
        }
    }
}

/// A running headless browser.
#[derive(Debug)]
pub struct Browser {
    chrome: Chrome,
    events: JoinHandle<()>,
    options: Options,
    _profile: TempDir,
}

impl Browser {
    pub async fn launch(options: Options) -> Result<Self> {
        // A profile of its own keeps a run apart from other runs and from the user's browser.
        let profile = tempfile::tempdir().context("could not create a browser profile")?;
        let mut config = BrowserConfig::builder()
            .new_headless_mode()
            .request_timeout(options.timeout)
            .user_data_dir(profile.path());
        if let Some(path) = &options.executable {
            config = config.chrome_executable(path);
        }
        if !options.sandbox {
            config = config.no_sandbox();
        }
        let config = config.build().map_err(|error| {
            anyhow!("{error}. Install Chrome, Chromium or Edge, or pass its path with --browser")
        })?;
        let (chrome, mut handler) = Chrome::launch(config)
            .await
            .context("could not start the browser")?;
        // The browser only makes progress while its events are being read.
        let events = tokio::spawn(async move { while handler.next().await.is_some() {} });
        Ok(Self {
            chrome,
            events,
            options,
            _profile: profile,
        })
    }
    /// Find the handle of one account.
    pub async fn lookup(&self, id: &str) -> Result<String> {
        // Every lookup gets a new page, so that a stuck page cannot affect the next one.
        let page = timeout(self.options.timeout, self.chrome.new_page("about:blank"))
            .await
            .context("the browser stopped responding")?
            .context("could not open a page")?;
        let outcome = timeout(self.options.timeout, self.find_handle(&page, id))
            .await
            .unwrap_or_else(|_| {
                Err(anyhow!(
                    "no handle after {} seconds",
                    self.options.timeout.as_secs_f32()
                ))
            });
        let _ = timeout(CLOSE_TIMEOUT, page.close()).await;
        outcome
    }
    pub async fn close(mut self) {
        let closed = timeout(CLOSE_TIMEOUT, async {
            self.chrome.close().await.is_ok() && self.chrome.wait().await.is_ok()
        })
        .await;
        if closed != Ok(true) {
            let _ = self.chrome.kill().await;
        }
        self.events.abort();
    }
    async fn find_handle(&self, page: &Page, id: &str) -> Result<String> {
        let url = Url::parse_with_params(&self.options.intent_url, [("user_id", id)])?;
        page.goto(url.as_str())
            .await
            .context("could not load the page")?;
        loop {
            // The page can navigate while the script runs, so an error here means try again.
            if let Ok(state) = page.evaluate(PAGE_STATE).await {
                let (url, ready): (String, bool) = state.into_value()?;
                if ready {
                    if let Ok(handle) = handle_from_url(&url) {
                        return Ok(handle);
                    }
                }
            }
            sleep(POLL_INTERVAL).await;
        }
    }
}

/// Take the handle from the address that the intent page redirects to.
///
/// The handle is the `screen_name` parameter, or else the last parameter. An
/// address that still ends in `user_id` has not been redirected.
pub fn handle_from_url(url: &str) -> Result<String> {
    let url = Url::parse(url)?;
    let (key, handle) = url
        .query_pairs()
        .find(|(key, _)| key == "screen_name")
        .or_else(|| url.query_pairs().last())
        .context("the address has no parameters")?;
    let valid = !handle.is_empty()
        && handle
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if key == "user_id" || !valid {
        bail!("the address has no handle");
    }
    Ok(handle.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_handle() {
        for url in [
            "https://x.com/intent/user?screen_name=some_one",
            "https://x.com/intent/user?screen_name=some_one&lang=en",
            "https://x.com/intent/user?user_id=42&screen_name=some_one#top",
            "https://x.com/intent/user?user_id=42&name=some_one",
        ] {
            assert_eq!(handle_from_url(url).unwrap(), "some_one", "{url}");
        }
    }
    #[test]
    fn rejects_addresses_without_a_handle() {
        for url in [
            "https://x.com/intent/user",
            "https://x.com/intent/user?user_id=42",
            "https://x.com/intent/user?screen_name=",
            "https://x.com/login?next=%2Fhome",
            "not an address",
        ] {
            assert!(handle_from_url(url).is_err(), "{url}");
        }
    }
}
