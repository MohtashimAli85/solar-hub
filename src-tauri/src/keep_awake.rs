use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};

static SYSTEM: Mutex<Option<Child>> = Mutex::new(None);

pub fn hold(wanted: bool) {
    if cfg!(feature = "e2e") || !cfg!(target_os = "macos") {
        return;
    }
    let mut child = SYSTEM.lock().unwrap_or_else(PoisonError::into_inner);
    set(&mut child, wanted, || {
        let pid = std::process::id().to_string();
        let mut command = Command::new("/usr/bin/caffeinate");
        command.args(["-i", "-w", &pid]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command
    });
}

pub fn release() {
    hold(false);
}

fn set(child: &mut Option<Child>, wanted: bool, command: impl FnOnce() -> Command) {
    let running = child.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None)));
    if wanted && !running {
        *child = command()
            .spawn()
            .map_err(|error| tracing::warn!("could not keep the computer awake: {error}"))
            .ok();
    } else if !wanted {
        if let Some(mut old) = child.take() {
            let _ = old.kill();
            let _ = old.wait();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sleeper() -> Command {
        let mut command = Command::new("sleep");
        command.arg("60");
        command
    }

    #[test]
    fn one_holder_at_a_time_replaced_if_it_died_and_gone_on_release() {
        let mut child = None;
        set(&mut child, true, sleeper);
        let first = child.as_ref().map(Child::id);
        set(&mut child, true, sleeper);
        assert_eq!(child.as_ref().map(Child::id), first);

        if let Some(held) = child.as_mut() {
            held.kill().unwrap();
            held.wait().unwrap();
        }
        set(&mut child, true, sleeper);
        assert_ne!(child.as_ref().map(Child::id), first);

        set(&mut child, false, sleeper);
        assert!(child.is_none());
    }
}
