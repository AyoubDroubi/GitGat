//! Started by `barrage` on Windows to watch over one git command. The name is
//! not `barrage`, so that whoever kills that by name leaves this one to stop
//! git.

fn main() {
    barrage_process::supervise_if_asked();
    eprintln!("barrage-guard is started by barrage only");
    std::process::exit(2);
}
