//! Shared UI-thread application state store isolated by [`WindowStamp`] validation.
use meari::domain::Value;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

#[derive(Default)]
struct StoreInner {
    revision: u64,
    entries: BTreeMap<String, Value>,
}

/// Single shared application state store accessible by root and secondary windows.
#[derive(Clone, Default)]
pub struct SharedAppState {
    inner: Rc<RefCell<StoreInner>>,
}

impl SharedAppState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn revision(&self) -> u64 {
        self.inner.borrow().revision
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.inner.borrow().entries.get(key).cloned()
    }

    pub fn set(&self, key: String, value: Value) -> Result<u64, String> {
        if key.trim().is_empty() || key.len() > 128 || key.chars().any(char::is_control) {
            return Err("shared state key must be a non-empty bounded identifier".into());
        }
        let mut inner = self.inner.borrow_mut();
        let next = inner
            .revision
            .checked_add(1)
            .ok_or_else(|| "shared state revision counter exhausted".to_owned())?;
        inner.revision = next;
        inner.entries.insert(key, value);
        Ok(next)
    }

    pub fn remove(&self, key: &str) -> Result<Option<Value>, String> {
        let mut inner = self.inner.borrow_mut();
        let removed = inner.entries.remove(key);
        if removed.is_some() {
            inner.revision = inner
                .revision
                .checked_add(1)
                .ok_or_else(|| "shared state revision counter exhausted".to_owned())?;
        }
        Ok(removed)
    }

    pub fn snapshot(&self) -> BTreeMap<String, Value> {
        self.inner.borrow().entries.clone()
    }
}
