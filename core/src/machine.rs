use crate::launch::parse_launch_args;
use crate::protocol::{AppState, ErrorKind, Event, Intent};

#[derive(Debug, Default)]
pub struct StateMachine {
    state: AppState,
    retry_state: Option<AppState>,
    active_profile: Option<String>,
}

impl StateMachine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> AppState {
        self.state
    }

    pub fn active_profile(&self) -> Option<&str> {
        self.active_profile.as_deref()
    }

    pub fn dispatch(&mut self, intent: Intent) -> Vec<Event> {
        let mut events = Vec::new();

        match (self.state, intent) {
            (AppState::Idle, Intent::Start { args }) => match parse_launch_args(&args) {
                Ok(req) => {
                    self.active_profile = req.profile.clone();
                    events.push(Event::LaunchRequested {
                        profile: req.profile,
                    });
                    self.transition(AppState::CheckingUpdate, &mut events);
                }
                Err(err) => {
                    self.fail(ErrorKind::Validation, err.to_string(), &mut events);
                }
            },
            (AppState::CheckingUpdate, Intent::UpdateChecked { needs_patch }) => {
                let next = if needs_patch {
                    AppState::Patching
                } else {
                    AppState::AwaitingLogin
                };
                self.transition(next, &mut events);
            }
            (AppState::Patching, Intent::PatchFinished) => {
                self.transition(AppState::AwaitingLogin, &mut events);
            }
            (AppState::AwaitingLogin, Intent::SubmitLogin { .. }) => {
                self.transition(AppState::LoggingIn, &mut events);
            }
            (
                AppState::LoggingIn,
                Intent::LoginSucceeded {
                    session_id,
                    remain_seconds,
                    subscription_type,
                },
            ) => {
                events.push(Event::LoginReady {
                    session_id,
                    remain_seconds,
                    subscription_type,
                });
                self.transition(AppState::GameRunning, &mut events);
            }
            (AppState::GameRunning, Intent::GameStarted { .. }) => {}
            (AppState::GameRunning, Intent::GameExited { .. }) => {
                self.transition(AppState::Syncing, &mut events);
            }
            (AppState::Syncing, Intent::SyncFinished) => {
                self.transition(AppState::Idle, &mut events);
            }
            (_, Intent::Fail { kind, message }) => {
                self.fail(kind, message, &mut events);
            }
            (AppState::Error, Intent::Retry) => {
                let target = self.retry_state.unwrap_or(AppState::Idle);
                self.transition(target, &mut events);
            }
            (_, Intent::Reset) => {
                self.retry_state = None;
                self.transition(AppState::Idle, &mut events);
            }
            (state, intent) => {
                self.fail(
                    ErrorKind::Internal,
                    format!("invalid transition from {state:?} on {intent:?}"),
                    &mut events,
                );
            }
        }

        events
    }

    fn transition(&mut self, next: AppState, events: &mut Vec<Event>) {
        if self.state != next {
            self.state = next;
            events.push(Event::StateChanged { state: next });
        }
    }

    fn fail(&mut self, kind: ErrorKind, message: String, events: &mut Vec<Event>) {
        if self.state != AppState::Error {
            self.retry_state = Some(self.state);
        }
        events.push(Event::ErrorOccurred { kind, message });
        self.transition(AppState::Error, events);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn happy_path_with_patch_and_sync() {
        let mut sm = StateMachine::new();
        assert_eq!(sm.state(), AppState::Idle);

        let ev = sm.dispatch(Intent::Start {
            args: vec!["aetheryte://launch?profile=main".into()],
        });
        assert_eq!(sm.state(), AppState::CheckingUpdate);
        assert_eq!(sm.active_profile(), Some("main"));
        assert!(ev.contains(&Event::LaunchRequested {
            profile: Some("main".into()),
        }));

        sm.dispatch(Intent::UpdateChecked { needs_patch: true });
        assert_eq!(sm.state(), AppState::Patching);

        sm.dispatch(Intent::PatchFinished);
        assert_eq!(sm.state(), AppState::AwaitingLogin);

        sm.dispatch(Intent::SubmitLogin {
            email: "a@b.c".into(),
            password: "secret".into(),
            otp: "123456".into(),
            recaptcha_token: "tok".into(),
        });
        assert_eq!(sm.state(), AppState::LoggingIn);

        sm.dispatch(Intent::LoginSucceeded {
            session_id: "sid".into(),
            remain_seconds: 100,
            subscription_type: 2,
        });
        assert_eq!(sm.state(), AppState::GameRunning);

        sm.dispatch(Intent::GameExited { exit_code: 0 });
        assert_eq!(sm.state(), AppState::Syncing);

        sm.dispatch(Intent::SyncFinished);
        assert_eq!(sm.state(), AppState::Idle);
    }

    #[test]
    fn retry_returns_to_state_before_error() {
        let mut sm = StateMachine::new();
        sm.dispatch(Intent::Start { args: vec![] });
        sm.dispatch(Intent::UpdateChecked { needs_patch: false });
        assert_eq!(sm.state(), AppState::AwaitingLogin);

        sm.dispatch(Intent::Fail {
            kind: ErrorKind::Auth,
            message: "invalid otp".into(),
        });
        assert_eq!(sm.state(), AppState::Error);

        sm.dispatch(Intent::Retry);
        assert_eq!(sm.state(), AppState::AwaitingLogin);
    }
}
