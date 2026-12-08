//! AVFoundation owns the protected video surface, clock, and content keys.
#![allow(unsafe_code)]

use block2::RcBlock;
use cortland_core::{CoreError, CoreResult};
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::ProtocolObject,
};
use objc2_av_foundation::{
    AVContentKeyRecipient, AVContentKeyRequest, AVContentKeyResponse, AVContentKeySession,
    AVContentKeySessionDelegate, AVContentKeySystemFairPlayStreaming, AVPlayer, AVPlayerItem,
    AVPlayerItemStatus, AVPlayerTimeControlStatus, AVURLAsset,
};
use objc2_av_kit::{AVPlayerView, AVPlayerViewControlsStyle};
use objc2_core_media::kCMTimeZero;
use objc2_foundation::{NSData, NSError, NSObject, NSObjectProtocol, NSRect, NSString, NSURL};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{ffi::c_void, ptr::NonNull};

type License = dyn Fn(&str, &[u8], bool) -> CoreResult<Vec<u8>> + Send + Sync;

struct KeyHandler {
    certificate: Vec<u8>,
    request_license: Arc<License>,
    closed: AtomicBool,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = Arc<KeyHandler>]
    struct CortlandVideoKeyDelegate;

    unsafe impl NSObjectProtocol for CortlandVideoKeyDelegate {}

    unsafe impl AVContentKeySessionDelegate for CortlandVideoKeyDelegate {
        #[unsafe(method(contentKeySession:didProvideContentKeyRequest:))]
        fn provide_key(&self, _: &AVContentKeySession, request: &AVContentKeyRequest) {
            self.serve(request, false);
        }

        #[unsafe(method(contentKeySession:didProvideRenewingContentKeyRequest:))]
        fn renew_key(&self, _: &AVContentKeySession, request: &AVContentKeyRequest) {
            self.serve(request, true);
        }
    }
);

impl CortlandVideoKeyDelegate {
    fn serve(&self, request: &AVContentKeyRequest, renewal: bool) {
        let handler = self.ivars().clone();
        if handler.closed.load(Ordering::Acquire) {
            return;
        }
        let uri = uri_for_request(request);
        if !uri.starts_with("skd://") {
            fail_key(request);
            return;
        }
        let identifier = NSData::with_bytes(uri.as_bytes());
        // SAFETY: The delegate receives a live AVContentKeyRequest, retained for the sendable completion block.
        let retained =
            unsafe { Retained::retain((request as *const AVContentKeyRequest).cast_mut()) }
                .expect("key request is non-null");
        let certificate = NSData::with_bytes(&handler.certificate);
        let complete = RcBlock::new(move |data: *mut NSData, _: *mut NSError| {
            if handler.closed.load(Ordering::Acquire) {
                return;
            }
            // SAFETY: AVFoundation passes either null or an NSData valid for this invocation.
            let Some(data) = (unsafe { data.as_ref() }) else {
                fail_key(&retained);
                return;
            };
            let challenge = data.to_vec();
            let work = handler.clone();
            let uri = uri.clone();
            let request = retained.clone();
            // Keep networking off AVFoundation's callback queue. AVContentKeyRequest is Send.
            DispatchQueue::global_queue(dispatch2::GlobalQueueIdentifier::QualityOfService(
                dispatch2::DispatchQoS::UserInitiated,
            )).exec_async(move || {
                if work.closed.load(Ordering::Acquire) {
                    return;
                }
                let license = (work.request_license)(&uri, &challenge, renewal);
                if work.closed.load(Ordering::Acquire) {
                    return;
                }
                if let Ok(license) = license {
                    let data = NSData::from_vec(license);
                    // SAFETY: The opaque response belongs to this request and is consumed by AVFoundation.
                    unsafe {
                        let response = AVContentKeyResponse::contentKeyResponseWithFairPlayStreamingKeyResponseData(&data);
                        request.processContentKeyResponse(&response);
                    }
                } else {
                    fail_key(&request);
                }
            });
        });
        // SAFETY: This is a FairPlay request and the callback owns thread-safe state for its lifetime.
        unsafe {
            request.makeStreamingContentKeyRequestDataForApp_contentIdentifier_options_completionHandler(
                &certificate,
                Some(&identifier),
                None,
                &complete,
            );
        }
    }
}

fn uri_for_request(request: &AVContentKeyRequest) -> String {
    // SAFETY: The identifier is retained by the request and read as a Foundation value.
    unsafe { request.identifier() }.map_or_else(String::new, |id| {
        id.downcast::<NSString>().map_or_else(
            |id| {
                id.downcast::<NSURL>()
                    .ok()
                    .and_then(|url| url.absoluteString())
                    .map_or_else(String::new, |text| text.to_string())
            },
            |text| text.to_string(),
        )
    })
}

fn fail_key(request: &AVContentKeyRequest) {
    // SAFETY: Forward an application error to the active AVFoundation request.
    unsafe {
        request.processContentKeyResponseError(&NSError::errorWithDomain_code_userInfo(
            &NSString::from_str("CortlandVideoLicense"),
            1,
            None,
        ));
    }
}

pub struct MusicVideoPlayer {
    view: Retained<AVPlayerView>,
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    asset: Retained<AVURLAsset>,
    keys: Option<ContentKeys>,
    has_video: bool,
}

struct ContentKeys {
    session: Retained<AVContentKeySession>,
    delegate: Retained<CortlandVideoKeyDelegate>,
    _queue: DispatchRetained<DispatchQueue>,
}

impl MusicVideoPlayer {
    pub fn new(
        stream: &str,
        certificate: Option<&[u8]>,
        has_video: bool,
        volume: u8,
        request_license: impl Fn(&str, &[u8], bool) -> CoreResult<Vec<u8>> + Send + Sync + 'static,
    ) -> CoreResult<Self> {
        let main = MainThreadMarker::new().ok_or(CoreError::Unavailable("Main video window"))?;
        let url = NSURL::URLWithString(&NSString::from_str(stream))
            .ok_or(CoreError::Unavailable("Apple Music video stream"))?;
        // SAFETY: The AppKit view is created on the main thread and kept detached until it is hosted.
        // AVFoundation keeps playback within its protected surface.
        unsafe {
            let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
            let keys = certificate.map(|certificate| {
                let state = Arc::new(KeyHandler {
                    certificate: certificate.to_vec(),
                    request_license: Arc::new(request_license),
                    closed: AtomicBool::new(false),
                });
                let queue = DispatchQueue::new("cortland.video.keys", None);
                let delegate = CortlandVideoKeyDelegate::alloc().set_ivars(state);
                let delegate: Retained<CortlandVideoKeyDelegate> = msg_send![super(delegate), init];
                let session = AVContentKeySession::contentKeySessionWithKeySystem(
                    AVContentKeySystemFairPlayStreaming,
                );
                session.setDelegate_queue(Some(ProtocolObject::from_ref(&*delegate)), Some(&queue));
                session.addContentKeyRecipient(
                    ProtocolObject::<dyn AVContentKeyRecipient>::from_ref(&*asset),
                );
                ContentKeys {
                    session,
                    delegate,
                    _queue: queue,
                }
            });
            let item = AVPlayerItem::playerItemWithAsset(&asset, main);
            let player = AVPlayer::playerWithPlayerItem(Some(&item), main);
            player.setVolume(f32::from(volume.min(100)) / 100.);
            let view = AVPlayerView::initWithFrame(AVPlayerView::alloc(main), NSRect::ZERO);
            view.setControlsStyle(AVPlayerViewControlsStyle::Inline);
            view.setShowsFullScreenToggleButton(has_video);
            view.setPlayer(Some(&player));
            Ok(Self {
                view,
                player,
                item,
                asset,
                keys,
                has_video,
            })
        }
    }

    /// The host may attach this detached AVPlayerView once and retain it for that attachment.
    pub fn native_view(&self) -> NonNull<c_void> {
        NonNull::from(&*self.view).cast()
    }

    pub fn play(&self) {
        // SAFETY: The view-owned player is accessed from the main thread.
        unsafe { self.player.play() }
    }

    pub fn toggle(&self) -> bool {
        // SAFETY: The view-owned player is accessed from the main thread.
        unsafe {
            let should_play = self.player.timeControlStatus() == AVPlayerTimeControlStatus::Paused;
            if should_play {
                let duration = self.item.duration().seconds();
                if duration.is_finite()
                    && duration > 0.
                    && self.player.currentTime().seconds() >= duration
                {
                    self.player.seekToTime(kCMTimeZero);
                }
                self.player.play();
            } else {
                self.player.pause();
            }
            should_play
        }
    }

    pub fn is_playing(&self) -> bool {
        // SAFETY: The view-owned player is accessed from the main thread.
        unsafe { self.player.timeControlStatus() == AVPlayerTimeControlStatus::Playing }
    }

    pub fn ready(&self) -> CoreResult<bool> {
        // SAFETY: The player, view, and item remain live on the main thread.
        unsafe {
            if self.item.status() == AVPlayerItemStatus::Failed {
                Err(CoreError::Playback(
                    "Apple Music could not play this stream.".into(),
                ))
            } else if !self.has_video {
                Ok(self.is_playing())
            } else {
                Ok(self.view.isReadyForDisplay())
            }
        }
    }
}

impl Drop for MusicVideoPlayer {
    fn drop(&mut self) {
        // SAFETY: The player is main-thread bound by its AppKit view. Shut down before releasing it.
        unsafe {
            self.player.pause();
            self.view.setPlayer(None);
            if let Some(keys) = &self.keys {
                keys.delegate.ivars().closed.store(true, Ordering::Release);
                keys.session.removeContentKeyRecipient(
                    ProtocolObject::<dyn AVContentKeyRecipient>::from_ref(&*self.asset),
                );
                keys.session.expire();
            }
        }
    }
}
