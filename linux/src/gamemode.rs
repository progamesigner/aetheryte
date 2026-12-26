//! Best-effort Linux GameMode registration via XDG Desktop Portal, with direct daemon fallback.

use relm4::gtk::{gio, glib};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Endpoint {
    bus: &'static str,
    path: &'static str,
    interface: &'static str,
}

const PORTAL: Endpoint = Endpoint {
    bus: "org.freedesktop.portal.Desktop",
    path: "/org/freedesktop/portal/desktop",
    interface: "org.freedesktop.portal.GameMode",
};

const DAEMON: Endpoint = Endpoint {
    bus: "com.feralinteractive.GameMode",
    path: "/com/feralinteractive/GameMode",
    interface: "com.feralinteractive.GameMode",
};

const ENDPOINTS: [Endpoint; 2] = [PORTAL, DAEMON];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Active,
    Unavailable,
}

fn outcome_from_code(code: i32) -> Outcome {
    if code == 0 {
        Outcome::Active
    } else {
        Outcome::Unavailable
    }
}

/// Asks the session's GameMode portal (or daemon) to prioritize `pid`; runs off the UI thread.
pub fn register(pid: u32) -> Outcome {
    call("RegisterGame", pid)
}

/// Releases `pid` from GameMode once the game exits; safe to ignore when unavailable.
pub fn unregister(pid: u32) -> Outcome {
    call("UnregisterGame", pid)
}

fn call(method: &str, pid: u32) -> Outcome {
    let Ok(pid) = i32::try_from(pid) else {
        return Outcome::Unavailable;
    };
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return Outcome::Unavailable;
    };
    let reply_type = glib::VariantTy::new("(i)").expect("valid variant type");
    let args = glib::Variant::tuple_from_iter([glib::Variant::from(pid)]);
    for endpoint in ENDPOINTS {
        let reply = connection.call_sync(
            Some(endpoint.bus),
            endpoint.path,
            endpoint.interface,
            method,
            Some(&args),
            Some(reply_type),
            gio::DBusCallFlags::NONE,
            2_000,
            gio::Cancellable::NONE,
        );
        if let Ok(value) = reply
            && let Some((code,)) = value.get::<(i32,)>()
            && outcome_from_code(code) == Outcome::Active
        {
            return Outcome::Active;
        }
    }
    Outcome::Unavailable
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_is_tried_before_direct_daemon() {
        assert_eq!(ENDPOINTS[0].interface, "org.freedesktop.portal.GameMode");
        assert_eq!(ENDPOINTS[1].interface, "com.feralinteractive.GameMode");
    }

    #[test]
    fn only_zero_means_gamemode_accepted_the_pid() {
        assert_eq!(outcome_from_code(0), Outcome::Active);
        assert_eq!(outcome_from_code(-1), Outcome::Unavailable);
        assert_eq!(outcome_from_code(-2), Outcome::Unavailable);
    }
}
