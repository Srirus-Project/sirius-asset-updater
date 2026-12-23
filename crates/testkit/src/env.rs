//! Environment variables of a test. The environment belongs to the whole process, and tests of one
//! program run at the same time.
use std::{
    ffi::OsString,
    sync::{Mutex, MutexGuard, PoisonError},
};

/// A variable with a name of its own, so that no other test can notice it. Dropping it removes the
/// variable.
pub struct Variable(String);

impl Variable {
    /// `purpose` becomes a part of the name.
    pub fn new(purpose: &str, value: &str) -> Self {
        let id = uuid::Uuid::new_v4().simple();
        let variable = Self(format!("SIRIUS_TEST_{purpose}_{id}"));
        variable.set(value);
        variable
    }

    pub fn name(&self) -> &str {
        &self.0
    }

    pub fn set(&self, value: &str) {
        std::env::set_var(&self.0, value);
    }

    pub fn unset(&self) {
        std::env::remove_var(&self.0);
    }
}

impl Drop for Variable {
    fn drop(&mut self) {
        self.unset();
    }
}

static LOCK: Mutex<()> = Mutex::new(());

/// The exclusive right to change variables whose names are given, among the tests that ask for it.
/// Dropping it restores their values.
pub struct Lock {
    before: Vec<(String, Option<OsString>)>,
    _guard: MutexGuard<'static, ()>,
}

/// Waits until no other test holds the lock.
pub fn lock() -> Lock {
    Lock {
        before: Vec::new(),
        // A failed test has restored its variables as well.
        _guard: LOCK.lock().unwrap_or_else(PoisonError::into_inner),
    }
}

impl Lock {
    pub fn set(&mut self, name: &str, value: &str) {
        self.save(name);
        std::env::set_var(name, value);
    }

    pub fn unset(&mut self, name: &str) {
        self.save(name);
        std::env::remove_var(name);
    }

    fn save(&mut self, name: &str) {
        self.before.push((name.into(), std::env::var_os(name)));
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // The oldest value of a name comes last.
        for (name, value) in self.before.drain(..).rev() {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
}

#[test]
fn variables_have_their_own_names_and_disappear() {
    let first = Variable::new("TOKEN", "one");
    let second = Variable::new("TOKEN", "two");
    assert_ne!(first.name(), second.name());
    assert_eq!(std::env::var(first.name()).unwrap(), "one");
    first.set("changed");
    assert_eq!(std::env::var(first.name()).unwrap(), "changed");
    second.unset();
    assert!(std::env::var_os(second.name()).is_none());
    let name = first.name().to_owned();
    drop(first);
    assert!(std::env::var_os(name).is_none());
}

#[test]
fn lock_excludes_other_tests_and_restores_the_first_values() {
    let present = Variable::new("PRESENT", "before");
    let absent = Variable::new("ABSENT", "");
    absent.unset();
    let mut lock = lock();
    for value in ["one", "two"] {
        lock.set(present.name(), value);
        lock.set(absent.name(), value);
    }
    lock.unset(present.name());
    assert!(std::env::var_os(present.name()).is_none());
    assert_eq!(std::env::var(absent.name()).unwrap(), "two");
    assert!(LOCK.try_lock().is_err());
    drop(lock);
    assert_eq!(std::env::var(present.name()).unwrap(), "before");
    assert!(std::env::var_os(absent.name()).is_none());
}
