// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! sigmaos-start-stop-daemon — pidfile daemon lifecycle.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use sigmaos_ssd::{find_pid, start, stop, SsdError};

const USAGE: &str = "usage: sigmaos-start-stop-daemon [options] --start|--stop|--status|--restart --exec CMD [ARGS]\n\
         \x20 options:\n\
         \x20  --pidfile FILE     pid file (enables --name lookup fallback)\n\
         \x20  --name NAME        process name for /proc scan\n\
         \x20  --start/--stop/--status/--restart\n\
         \x20  --exec CMD [ARGS]  command to run on --start\n\
         \x20  --oknodo            exit 0 if already running / not running\n\
         \x20  -h                  this help";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut action = String::new();
    let mut pidfile: Option<PathBuf> = None;
    let mut name: Option<String> = None;
    let mut exec_argv: Vec<String> = Vec::new();
    let mut oknodo = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--start" => action = "start".into(),
            "--stop" => action = "stop".into(),
            "--status" => action = "status".into(),
            "--restart" => action = "restart".into(),
            "--pidfile" => {
                i += 1;
                pidfile = args.get(i).map(PathBuf::from);
            }
            "--name" => {
                i += 1;
                name = args.get(i).cloned();
            }
            "--exec" => {
                exec_argv = args[i + 1..].to_vec();
                break;
            }
            "--oknodo" => oknodo = true,
            "-h" | "--help" => help(),
            a if a.starts_with('-') => usage(),
            _ => usage(),
        }
        i += 1;
    }
    if action.is_empty() {
        usage();
    }
    let pf = pidfile.as_deref();
    let result = match action.as_str() {
        "start" => {
            if let Some(pid) = find_pid(pf, name.as_deref()) {
                if oknodo {
                    println!("already running (pid {pid})");
                    return ExitCode::SUCCESS;
                }
                Err(SsdError::AlreadyRunning(format!("pid {pid}")))
            } else {
                match start(&exec_argv, pf) {
                    Ok(pid) => {
                        println!("started pid {pid}");
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
        }
        "stop" => match find_pid(pf, name.as_deref()) {
            Some(pid) => match stop(pid, 10_000) {
                Ok(()) => {
                    if let Some(p) = pf {
                        let _ = std::fs::remove_file(p);
                    }
                    println!("stopped pid {pid}");
                    Ok(())
                }
                Err(e) => Err(e),
            },
            None => {
                if oknodo {
                    println!("not running");
                    Ok(())
                } else {
                    Err(SsdError::NotRunning(
                        name.unwrap_or_else(|| "process".into()),
                    ))
                }
            }
        },
        "status" => match find_pid(pf, name.as_deref()) {
            Some(pid) => {
                println!("running (pid {pid})");
                Ok(())
            }
            None => {
                println!("not running");
                if oknodo {
                    Ok(())
                } else {
                    Err(SsdError::NotRunning(
                        name.unwrap_or_else(|| "process".into()),
                    ))
                }
            }
        },
        "restart" => {
            // stop then start
            if let Some(pid) = find_pid(pf, name.as_deref()) {
                let _ = stop(pid, 10_000);
            }
            if let Some(p) = pf {
                let _ = std::fs::remove_file(p);
            }
            match start(&exec_argv, pf) {
                Ok(pid) => {
                    println!("restarted pid {pid}");
                    Ok(())
                }
                Err(e) => Err(e),
            }
        }
        _ => unreachable!(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(SsdError::NotRunning(_)) if action == "status" => {
            // LSB status contract: 3 = program is not running
            ExitCode::from(3)
        }
        Err(e) => {
            eprintln!("sigmaos-start-stop-daemon: {e}");
            ExitCode::FAILURE
        }
    }
}
