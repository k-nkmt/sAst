mod ast_json;
mod cli;
mod config_loader;
mod diff;
mod dump;
mod macro_table_json;
mod render;
mod sarif;
#[cfg(feature = "self-update")]
mod self_update;

fn main() {
    std::process::exit(cli::run());
}
