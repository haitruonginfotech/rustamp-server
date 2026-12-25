fn main() {
    let dir = rustamp_core::data_dir();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    if let Err(e) = rt.block_on(rustamp_daemon::run(&dir)) {
        eprintln!("rustampd: {e}");
        std::process::exit(1);
    }
}
