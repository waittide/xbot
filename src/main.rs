use std::path::PathBuf;

use xbot_server::ServerOptions;

fn usage_text() -> &'static str {
    "Usage: xbot [COMMAND] [OPTIONS]

Commands:
  serve                     Start the XBot gateway server (default when omitted)

Options:
  --host <HOST>             Bind host address [env: XBOT_HOST] [default: 127.0.0.1]
  --port <PORT>             Bind TCP port [env: XBOT_PORT] [default: 5099]
  --dir, --data-dir <DIR>   Working/data directory [env: XBOT_DATA_DIR] [default: .]
  --web-dist <DIR>          Frontend static dist directory [env: XBOT_WEB_DIST] [default: web/dist]
  -h, --help                Print help information
  -V, --version             Print version information"
}

#[derive(Debug, PartialEq, Eq)]
enum CliAction {
    Run(CliParsedOpts),
    Help,
    Version,
}

#[derive(Debug, PartialEq, Eq)]
struct CliParsedOpts {
    host: String,
    port: u16,
    work_dir: PathBuf,
    web_dist: PathBuf,
}

fn parse_cli<I>(
    args: I,
    default_host: String,
    default_port: u16,
    default_work_dir: PathBuf,
    default_web_dist: PathBuf,
) -> Result<CliAction, String>
where
    I: IntoIterator<Item = String>,
{
    let mut host = default_host;
    let mut port = default_port;
    let mut work_dir = default_work_dir;
    let mut web_dist = default_web_dist;

    let mut iter = args.into_iter().peekable();
    if iter.peek().is_some_and(|arg| arg == "serve") {
        let _ = iter.next();
    }
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "--host" => {
                let v = iter
                    .next()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "missing value for '--host'".to_string())?;
                host = v;
            }
            "--port" => {
                let v = iter
                    .next()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "missing value for '--port'".to_string())?;
                port = v
                    .parse::<u16>()
                    .map_err(|_| format!("invalid port value '{v}' for '--port'"))?;
            }
            "--dir" | "--data-dir" => {
                let v = iter
                    .next()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("missing value for '{arg}'"))?;
                work_dir = PathBuf::from(v);
            }
            "--web-dist" => {
                let v = iter
                    .next()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "missing value for '--web-dist'".to_string())?;
                web_dist = PathBuf::from(v);
            }
            _ => {
                if let Some(v) = arg.strip_prefix("--host=") {
                    if v.is_empty() {
                        return Err("missing value for '--host'".to_string());
                    }
                    host = v.to_string();
                } else if let Some(v) = arg.strip_prefix("--port=") {
                    if v.is_empty() {
                        return Err("missing value for '--port'".to_string());
                    }
                    port = v
                        .parse::<u16>()
                        .map_err(|_| format!("invalid port value '{v}' for '--port'"))?;
                } else if let Some(v) = arg
                    .strip_prefix("--data-dir=")
                    .or_else(|| arg.strip_prefix("--dir="))
                {
                    if v.is_empty() {
                        return Err(format!("missing value for '{arg}'"));
                    }
                    work_dir = PathBuf::from(v);
                } else if let Some(v) = arg.strip_prefix("--web-dist=") {
                    if v.is_empty() {
                        return Err("missing value for '--web-dist'".to_string());
                    }
                    web_dist = PathBuf::from(v);
                } else {
                    return Err(format!("unknown argument '{arg}'"));
                }
            }
        }
    }

    Ok(CliAction::Run(CliParsedOpts {
        host,
        port,
        work_dir,
        web_dist,
    }))
}

#[tokio::main]
async fn main() {
    let default_host = std::env::var("XBOT_HOST")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let default_port: u16 = std::env::var("XBOT_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5099);
    let default_work_dir = std::env::var("XBOT_DATA_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let default_web_dist = std::env::var("XBOT_WEB_DIST")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("web/dist"));

    let parsed = match parse_cli(
        std::env::args().skip(1),
        default_host,
        default_port,
        default_work_dir,
        default_web_dist,
    ) {
        Ok(CliAction::Help) => {
            println!("{}", usage_text());
            return;
        }
        Ok(CliAction::Version) => {
            println!("xbot {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Ok(CliAction::Run(opts)) => opts,
        Err(err) => {
            eprintln!("error: {err}\n\n{}", usage_text());
            std::process::exit(2);
        }
    };

    let opts = ServerOptions {
        host: parsed.host,
        port: parsed.port,
        work_dir: parsed.work_dir,
        web_dist: parsed.web_dist,
    };

    if let Err(e) = xbot_server::run_server(opts).await {
        eprintln!("fatal xbot server error: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> (String, u16, PathBuf, PathBuf) {
        (
            "127.0.0.1".to_string(),
            5099,
            PathBuf::from("."),
            PathBuf::from("web/dist"),
        )
    }

    #[test]
    fn test_cli_help_and_version() {
        let (h, p, d, w) = defaults();
        assert_eq!(
            parse_cli(
                vec!["--help".to_string()],
                h.clone(),
                p,
                d.clone(),
                w.clone()
            ),
            Ok(CliAction::Help)
        );
        assert_eq!(
            parse_cli(vec!["-h".to_string()], h.clone(), p, d.clone(), w.clone()),
            Ok(CliAction::Help)
        );
        assert_eq!(
            parse_cli(
                vec!["--version".to_string()],
                h.clone(),
                p,
                d.clone(),
                w.clone()
            ),
            Ok(CliAction::Version)
        );
        assert_eq!(
            parse_cli(vec!["-V".to_string()], h, p, d, w),
            Ok(CliAction::Version)
        );
    }

    #[test]
    fn test_cli_flags_and_errors() {
        let (h, p, d, w) = defaults();
        let res = parse_cli(
            vec![
                "--host".to_string(),
                "0.0.0.0".to_string(),
                "--port".to_string(),
                "6100".to_string(),
                "--data-dir".to_string(),
                "/tmp/xbot_data".to_string(),
                "--web-dist".to_string(),
                "/tmp/xbot_web".to_string(),
            ],
            h.clone(),
            p,
            d.clone(),
            w.clone(),
        )
        .unwrap();
        assert_eq!(
            res,
            CliAction::Run(CliParsedOpts {
                host: "0.0.0.0".to_string(),
                port: 6100,
                work_dir: PathBuf::from("/tmp/xbot_data"),
                web_dist: PathBuf::from("/tmp/xbot_web"),
            })
        );

        assert!(
            parse_cli(
                vec!["--unknown".to_string()],
                h.clone(),
                p,
                d.clone(),
                w.clone()
            )
            .is_err()
        );
        assert!(
            parse_cli(
                vec!["--host".to_string()],
                h.clone(),
                p,
                d.clone(),
                w.clone()
            )
            .is_err()
        );
        assert!(
            parse_cli(
                vec!["--web-dist".to_string()],
                h.clone(),
                p,
                d.clone(),
                w.clone()
            )
            .is_err()
        );
        assert!(
            parse_cli(
                vec!["--port".to_string(), "not_a_port".to_string()],
                h.clone(),
                p,
                d.clone(),
                w.clone()
            )
            .is_err()
        );

        let serve_res = parse_cli(
            vec![
                "serve".to_string(),
                "--host".to_string(),
                "0.0.0.0".to_string(),
                "--port".to_string(),
                "6200".to_string(),
            ],
            h.clone(),
            p,
            d.clone(),
            w.clone(),
        )
        .unwrap();
        assert_eq!(
            serve_res,
            CliAction::Run(CliParsedOpts {
                host: "0.0.0.0".to_string(),
                port: 6200,
                work_dir: PathBuf::from("."),
                web_dist: PathBuf::from("web/dist"),
            })
        );
        assert_eq!(
            parse_cli(vec!["serve".to_string(), "--help".to_string()], h, p, d, w),
            Ok(CliAction::Help)
        );
    }
}
