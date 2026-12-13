// The following code is completely taken from the Rust compiler, rustc.

use std::cell::UnsafeCell;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::{RwLock, RwLockReadGuard, RwLockWriteGuard};

/// A value that can be frozen in place to allow lock-free reads.
///
/// Before freezing, access requires a guard. Drop all guards held by the
/// current thread before calling `write` or `freeze` to avoid deadlock.
pub struct FreezeLock<T> {
    data: UnsafeCell<T>,
    frozen: AtomicBool,
    lock: RwLock<()>,
}

// SAFETY: Writers hold the exclusive lock and check the flag under that lock.
// Freezing takes the same lock and permanently disables writes. Readers either
// hold a shared lock or observe the release store with an acquire load.
// Writers can replace T across threads, and readers can share &T.
unsafe impl<T: Send + Sync> Sync for FreezeLock<T> {}

impl<T> FreezeLock<T> {
    pub const fn new(value: T) -> Self {
        Self {
            data: UnsafeCell::new(value),
            frozen: AtomicBool::new(false),
            lock: RwLock::new(()),
        }
    }

    pub fn is_frozen(&self) -> bool {
        self.frozen.load(Ordering::Acquire)
    }

    /// Reads without freezing. Once frozen, this skips the lock entirely.
    pub fn read(&self) -> FreezeReadGuard<'_, T> {
        let guard = (!self.is_frozen()).then(|| self.lock.read());
        FreezeReadGuard {
            // SAFETY: Either the guard excludes writers or writes have ended.
            value: unsafe { &*self.data.get() },
            _guard: guard,
        }
    }

    /// Waits for exclusive access. Panics if the value has been frozen.
    #[track_caller]
    pub fn write(&self) -> FreezeWriteGuard<'_, T> {
        self.write_inner(true)
            .expect("cannot write to a frozen FreezeLock")
    }

    /// Returns `None` immediately if the lock is busy or frozen.
    pub fn try_write(&self) -> Option<FreezeWriteGuard<'_, T>> {
        self.write_inner(false)
    }

    fn write_inner(&self, blocking: bool) -> Option<FreezeWriteGuard<'_, T>> {
        let guard = if blocking {
            self.lock.write()
        } else {
            self.lock.try_write()?
        };

        // A freeze may have completed while we waited. The lock synchronizes
        // this check with the store in `freeze`.
        if self.frozen.load(Ordering::Relaxed) {
            return None;
        }

        Some(FreezeWriteGuard {
            // SAFETY: The guard excludes other readers, writers and freezing.
            // No unguarded reference can exist while the flag is false.
            value: unsafe { &mut *self.data.get() },
            _guard: guard,
        })
    }

    /// Returns the shared value only if it has already been frozen.
    pub fn get(&self) -> Option<&T> {
        if self.is_frozen() {
            // SAFETY: The acquire load observed the final writes to the value.
            Some(unsafe { &*self.data.get() })
        } else {
            None
        }
    }

    /// Waits for outstanding guards and permanently prevents new writers.
    /// Repeated calls return the same reference.
    pub fn freeze(&self) -> &T {
        if !self.is_frozen() {
            let _guard = self.lock.write();
            self.frozen.store(true, Ordering::Release);
        }

        // SAFETY: We either froze the value ourselves or acquired the flag.
        unsafe { &*self.data.get() }
    }
}

pub struct FreezeReadGuard<'a, T> {
    value: &'a T,
    _guard: Option<RwLockReadGuard<'a, ()>>,
}

impl<T> Deref for FreezeReadGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value
    }
}

pub struct FreezeWriteGuard<'a, T> {
    value: &'a mut T,
    _guard: RwLockWriteGuard<'a, ()>,
}

impl<T> Deref for FreezeWriteGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value
    }
}

impl<T> DerefMut for FreezeWriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value
    }
}
