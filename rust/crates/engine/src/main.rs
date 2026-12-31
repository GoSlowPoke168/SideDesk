#![windows_subsystem = "windows"]
#![forbid(unsafe_code)]

mod agent;
mod control;
mod deed;
mod desks;
mod engine;
mod fault;
mod fields;
mod history;
mod host;
mod keys;
mod linux;
#[cfg(test)]
mod pretend;
mod screen;
mod server;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let code = match arguments.as_slice() {
        ["host"] => host::run(),
        ["agent"] => agent::run(false),
        // From itself, after a crash.
        ["agent", "again"] => agent::run(true),
        // From the agent, for what Windows itself has to open.
        ["open", file] => agent::open(file),
        ["linux", distro] => linux::run(distro),
        _ => 2,
    };
    std::process::exit(code);
}
