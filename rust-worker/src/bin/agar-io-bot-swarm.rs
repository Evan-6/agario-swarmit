use agar_io_bot_swarm::runtime::{parse_args, run_swarm};

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() {
    let cfg = match parse_args() {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    if let Err(err) = run_swarm(cfg).await {
        eprintln!("{err}");
        std::process::exit(1);
    }
}
