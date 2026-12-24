# twix

Toy command line tool to process Twitter (X) archive data. Twix is a portmanteau of Twitter and X.

An archive lists the accounts you follow by number only. `twix process` finds the handle of each one.

## Requirements

- Rust 1.85 or later
- Chrome, Chromium or Edge

## Install

```sh
cargo install --git https://github.com/jhwohlgemuth/twix
```

## Usage

1. Request your archive in the X settings, under **Your account** > **Download an archive of your data**, and unzip it when it arrives.
2. Run twix on `data/following.js`:

   ```sh
   twix process --following data/following.js
   ```

If your archive splits the list into several files, pass them all:

```sh
twix process --following data/following.js data/following-part1.js
```

You can also pass account identifiers directly:

```sh
twix process --ids 1001,1002
```

### Results

Results are saved to `following.csv`, or to the file you pass with `--output`:

```csv
account_id,handle,error
1001,some_one,
1002,,no handle after 30 seconds
```

Each row is saved as soon as its lookup ends. Run the same command again to continue an interrupted run. Handles that were already found are kept, and failed lookups are tried again after the new ones.

An account that was suspended or deleted has no handle to find, so its lookup fails every time. twix stops after 10 failures in a row, because that usually means that the network, the browser or X is the problem.

### Options

| Option | Meaning | Default |
| --- | --- | --- |
| `-f`, `--following <PATH>...` | Archive files to read | |
| `-i`, `--ids <LIST>` | Account identifiers, separated by commas | |
| `-o`, `--output <PATH>` | CSV file to save the results to | `following.csv` |
| `-t`, `--timeout <SECONDS>` | How long to wait for each account | `30` |
| `-b`, `--browser <PATH>` | Browser executable | detected |
| `--no-sandbox` | Run the browser without its sandbox, which is needed as root in a container | |

## A note on X's terms

twix opens a public X page for each account in a headless browser. X's terms of service restrict automated access, so check them before you use it.

## Development

```sh
cargo test                          # tests that need no browser
cargo test -- --include-ignored     # all tests
```

The browser tests use a local page instead of X. Set `CHROME` to the path of a browser that is not detected.

## License

[MIT](LICENSE)
