//! This thread's place in a COM apartment, held for as long as COM objects are used on it.

use std::marker::PhantomData;

use windows::Win32::System::Com::{
    COINIT, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
};

/// This thread's membership of a COM apartment, given up when dropped. Hold it until every COM
/// object made on the thread is dropped. It stays on the thread it was made on.
pub(crate) struct Apartment(PhantomData<*const ()>);

impl Apartment {
    /// Joins a single-threaded apartment, as GPUI's UI thread is, or the one this thread is
    /// already in.
    pub(crate) fn single_threaded() -> windows::core::Result<Self> {
        Self::join(COINIT_APARTMENTTHREADED)
    }

    /// Joins the multithreaded apartment, or the one this thread is already in.
    #[cfg_attr(
        not(any(test, feature = "ui-automation-test")),
        expect(
            dead_code,
            reason = "only the UI Automation tests run COM multithreaded"
        )
    )]
    pub(crate) fn multithreaded() -> windows::core::Result<Self> {
        Self::join(COINIT_MULTITHREADED)
    }

    fn join(kind: COINIT) -> windows::core::Result<Self> {
        // SAFETY: a success, including S_FALSE for a thread already in this apartment, is
        // balanced by the CoUninitialize in drop on this same thread.
        unsafe { CoInitializeEx(None, kind) }.ok()?;
        Ok(Self(PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful CoInitializeEx that made this value, on its thread.
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_a_new_thread(test: impl FnOnce() + Send + 'static) {
        std::thread::spawn(test).join().unwrap();
    }

    #[test]
    fn a_thread_that_leaves_an_apartment_can_join_the_other_kind() {
        on_a_new_thread(|| {
            drop(Apartment::multithreaded().unwrap());
            drop(Apartment::single_threaded().unwrap());
            drop(Apartment::multithreaded().unwrap());
        });
    }

    #[test]
    fn joining_twice_takes_two_leavings() {
        on_a_new_thread(|| {
            let first = Apartment::single_threaded().unwrap();
            let second = Apartment::single_threaded().unwrap();
            drop(second);
            assert!(
                Apartment::multithreaded().is_err(),
                "the thread is still in the first apartment"
            );
            drop(first);
            drop(Apartment::multithreaded().unwrap());
        });
    }
}
