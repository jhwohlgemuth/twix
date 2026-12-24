use anyhow::{bail, Result};
use clap::{Args, Parser, Subcommand, ValueHint};
use indicatif::{ProgressBar, ProgressStyle};
use std::path::PathBuf;
use std::time::Duration;
use twix::archive::{clean_ids, read_following};
use twix::browser::{Browser, Options, INTENT_URL};
use twix::results::{Results, Row};

const PROGRESS_BAR_TEMPLATE: &str = "{spinner:.green} {pos}/{len} [{bar:.green}] {msg}";
/// This many failures in a row mean that something other than the accounts is wrong.
const MAX_FAILURES_IN_A_ROW: usize = 10;

/// Process Twitter (X) archive data
#[derive(Debug, Parser)]
#[command(author, version, about)]
struct Arguments {
    #[command(subcommand)]
    command: Commands,
}
#[derive(Debug, Subcommand)]
enum Commands {
    /// Find the handles of the accounts you follow
    ///
    /// Results are saved after every lookup. Run the same command again to
    /// continue an interrupted run and to retry the lookups that failed.
    Process(ProcessArguments),
}
#[derive(Debug, Args)]
struct ProcessArguments {
    #[command(flatten)]
    source: Source,
    /// CSV file to save the results to
    #[arg(short, long, value_name = "PATH", default_value = "following.csv", value_hint = ValueHint::FilePath)]
    output: PathBuf,
    /// Seconds to wait for each account
    #[arg(short, long, value_name = "SECONDS", default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..))]
    timeout: u64,
    /// Chrome, Chromium or Edge executable [default: detected]
    #[arg(short, long, value_name = "PATH", value_hint = ValueHint::ExecutablePath)]
    browser: Option<PathBuf>,
    /// Run the browser without its sandbox, which is needed as root in a container
    #[arg(long)]
    no_sandbox: bool,
    /// Page to look accounts up on, for tests
    #[arg(long, hide = true, default_value = INTENT_URL)]
    intent_url: String,
}
#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
struct Source {
    /// The following.js file from your archive, and any further parts of it
    #[arg(short, long, value_name = "PATH", num_args = 1.., value_hint = ValueHint::FilePath)]
    following: Vec<PathBuf>,
    /// Account identifiers, separated by commas
    #[arg(short, long, value_name = "LIST", value_delimiter = ',')]
    ids: Vec<String>,
}

async fn process(arguments: ProcessArguments) -> Result<()> {
    let mut ids = arguments.source.ids;
    for path in &arguments.source.following {
        ids.extend(read_following(path)?);
    }
    let ids = clean_ids(ids)?;
    let mut results = Results::open(&arguments.output)?;
    let total = ids.len();
    let pending = results.pending(ids);
    if pending.len() < total {
        eprintln!("Skipping {} finished accounts", total - pending.len());
    }
    if pending.is_empty() {
        return Ok(());
    }
    let browser = Browser::launch(Options {
        executable: arguments.browser,
        intent_url: arguments.intent_url,
        timeout: Duration::from_secs(arguments.timeout),
        sandbox: !arguments.no_sandbox,
    })
    .await?;
    let outcome = tokio::select! {
        outcome = lookup_all(&browser, &pending, &mut results) => outcome,
        _ = tokio::signal::ctrl_c() => Err(anyhow::anyhow!("interrupted")),
    };
    browser.close().await;
    results.finish()?;
    let output = arguments.output.display();
    match outcome {
        Ok(0) => eprintln!("Saved all results to {output}"),
        Ok(failed) => eprintln!(
            "Saved results to {output}, with {failed} of {} lookups failed. Run the same command again to retry them.",
            pending.len()
        ),
        Err(error) => {
            return Err(error.context(format!(
                "stopped early, results so far are in {output}. Run the same command again to continue"
            )))
        }
    }
    Ok(())
}
/// Look up every account and return how many lookups failed.
async fn lookup_all(browser: &Browser, ids: &[String], results: &mut Results) -> Result<usize> {
    let progress = ProgressBar::new(ids.len() as u64)
        .with_style(ProgressStyle::with_template(PROGRESS_BAR_TEMPLATE)?);
    let mut failed = 0;
    let mut failed_in_a_row = 0;
    for id in ids {
        progress.set_message(format!("Processing {id}..."));
        let outcome = browser.lookup(id).await;
        results.append(&Row::new(id, &outcome))?;
        progress.inc(1);
        match outcome {
            Ok(_) => failed_in_a_row = 0,
            Err(error) => {
                progress.suspend(|| eprintln!("{id}: {error:#}"));
                failed += 1;
                failed_in_a_row += 1;
            }
        }
        if failed_in_a_row == MAX_FAILURES_IN_A_ROW {
            bail!("{MAX_FAILURES_IN_A_ROW} lookups in a row failed");
        }
    }
    progress.finish_and_clear();
    Ok(failed)
}

#[tokio::main]
async fn main() -> Result<()> {
    match Arguments::parse().command {
        Commands::Process(arguments) => process(arguments).await,
    }
}
