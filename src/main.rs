use std::path::PathBuf;

use ntqq_server::ServerOptions;

#[tokio::main]
async fn main() {
    let mut host = std::env::var("NTQQ_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let mut port: u16 = std::env::var("NTQQ_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5099);
    let mut work_dir = PathBuf::from(".");

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--host" => {
                if let Some(v) = args.next() {
                    host = v;
                }
            }
            "--port" => {
                if let Some(v) = args.next()
                    && let Ok(p) = v.parse()
                {
                    port = p;
                }
            }
            "--dir" | "--data-dir" => {
                if let Some(v) = args.next() {
                    work_dir = PathBuf::from(v);
                }
            }
            _ => {}
        }
    }

    let opts = ServerOptions {
        host,
        port,
        work_dir,
        webui_dist: PathBuf::from("webui/dist"),
    };

    if let Err(e) = ntqq_server::run_server(opts).await {
        eprintln!("fatal server error: {e}");
        std::process::exit(1);
    }
}
