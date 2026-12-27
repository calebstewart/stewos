//! stewos-elevate: `doas` and `run0` that start the command as a transient
//! unit, authorised by polkit with a prompt that says what will run.
//!
//! One binary, three names. `doas` and `run0` are the client, each with its
//! own command line; `stewos-elevated` is the root helper that
//! `stewos-elevate.socket` starts for each connection. See helper.rs for why
//! the helper exists at all.

mod cli;
mod client;
mod helper;
mod polkit;
mod proto;
mod pty;
mod quote;
mod sys;
mod systemd;

use proto::Mode;

fn main() {
    let mut args = std::env::args_os();
    let arg0 = args.next().unwrap_or_default();
    let rest: Vec<_> = args.collect();
    let status = match client::program_name(&arg0).as_str() {
        "stewos-elevated" => helper::main(),
        "run0" => client::main(Mode::Run0, rest),
        // doas, and the package's own name.
        _ => client::main(Mode::Doas, rest),
    };
    std::process::exit(status);
}
