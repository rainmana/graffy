//! Transient model activity for live displays. The transcript and journal
//! receive the completed, budgeted result through the normal executor path.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

/// The latest call in a frontend's sequential turn. Only its owner keeps it
/// alive, so cancellation (dropping the request future) clears the display.
#[derive(Clone, Debug, Default)]
pub struct ModelProgress(Arc<Mutex<Weak<ModelCallProgress>>>);

#[derive(Debug)]
pub struct ModelCallProgress {
    purpose: String,
    started: Instant,
    text_bytes: AtomicU64,
}

impl ModelProgress {
    pub fn begin(&self, purpose: &str) -> Arc<ModelCallProgress> {
        let call = Arc::new(ModelCallProgress {
            purpose: purpose.to_owned(),
            started: Instant::now(),
            text_bytes: AtomicU64::new(0),
        });
        *self.0.lock().unwrap() = Arc::downgrade(&call);
        call
    }

    pub fn status(&self) -> Option<String> {
        let call = self.0.lock().unwrap().upgrade()?;
        let seconds = call.started.elapsed().as_secs();
        let bytes = call.text_bytes.load(Ordering::Relaxed);
        let label = if bytes == 0 {
            "waiting for model".to_owned()
        } else {
            format!("{bytes} text bytes received")
        };
        Some(format!("{} · {label} · {seconds}s", call.purpose))
    }
}

impl ModelCallProgress {
    pub fn received(&self, bytes: usize) {
        self.text_bytes.fetch_add(bytes as u64, Ordering::Relaxed);
    }
}
