//! AVFoundation may discard queued packets during a route change without
//! stopping its clock. Only the audio worker may rebuild the stream.
use block2::RcBlock;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_av_foundation::{
    AVSampleBufferAudioRenderer, AVSampleBufferAudioRendererWasFlushedAutomaticallyNotification,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol};
use std::{
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) struct FlushObserver {
    token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    discarded: Arc<AtomicBool>,
}

impl FlushObserver {
    pub(super) fn new(audio: &AVSampleBufferAudioRenderer) -> Self {
        let discarded = Arc::new(AtomicBool::new(false));
        let flag = discarded.clone();
        let notify = RcBlock::new(move |_: NonNull<NSNotification>| {
            flag.store(true, Ordering::Relaxed);
        });
        // SAFETY: The renderer outlives the registration. Delivery can occur
        // on any thread. The block retains only its own atomic flag.
        let token = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(AVSampleBufferAudioRendererWasFlushedAutomaticallyNotification),
                Some(audio),
                None,
                &notify,
            )
        };
        Self { token, discarded }
    }

    pub(super) fn discarded(&self) -> bool {
        self.discarded.load(Ordering::Relaxed)
    }
}

impl Drop for FlushObserver {
    fn drop(&mut self) {
        // SAFETY: This is the original token from this notification center.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(self.token.as_ref()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(sender: &AVSampleBufferAudioRenderer) {
        // SAFETY: Post the renderer notification with the matching sender type.
        unsafe {
            NSNotificationCenter::defaultCenter().postNotificationName_object(
                AVSampleBufferAudioRendererWasFlushedAutomaticallyNotification,
                Some(sender),
            );
        }
    }

    #[test]
    fn a_flushed_queue_cannot_advance_the_playhead_until_reset() {
        use super::super::{JOC_48KHZ, Renderer};
        let mut renderer = Renderer::open(JOC_48KHZ, 48000, 0.).unwrap();
        post(&renderer.audio);
        assert!(!renderer.queue_was_flushed());
        renderer
            .flush
            .get_or_init(|| FlushObserver::new(&renderer.audio));
        renderer.set_rate(0., Some(48000));
        assert_eq!(renderer.position(), 48000);
        post(&renderer.audio);
        renderer.set_rate(0., Some(72000));
        assert_eq!(renderer.position(), 48000);
        renderer.reset(0.);
        assert!(!renderer.queue_was_flushed());
        assert_eq!(renderer.position(), 0);
    }

    #[test]
    fn only_the_affected_renderer_is_invalidated_until_reset_or_teardown() {
        // SAFETY: The test owns both renderers until after observer removal.
        let (audio, other) = unsafe {
            (
                AVSampleBufferAudioRenderer::new(),
                AVSampleBufferAudioRenderer::new(),
            )
        };
        let observer = FlushObserver::new(&audio);
        post(&other);
        assert!(!observer.discarded());
        post(&audio);
        assert!(observer.discarded());
        drop(observer);
        let observer = FlushObserver::new(&audio);
        let flag = observer.discarded.clone();
        drop(observer);
        post(&audio);
        assert!(!flag.load(Ordering::Relaxed));
    }
}
