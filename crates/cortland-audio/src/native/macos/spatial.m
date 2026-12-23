#import <AudioToolbox/AudioToolbox.h>
#import <AVFoundation/AVFoundation.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreMedia/CoreMedia.h>
#include <dlfcn.h>
#include <pthread/qos.h>
#include <stdbool.h>
#include <stdint.h>

static const AudioFormatID atmosFormat = 'ec+3';
static _Thread_local bool submittingAtmos;

static bool advertisesAtmos(CMAudioFormatDescriptionRef format) {
    size_t size = 0;
    const AudioFormatListItem *formats = CMAudioFormatDescriptionGetFormatList(format, &size);
    for (size_t i = 0; formats && i < size / sizeof(*formats); i++) {
        if (formats[i].mASBD.mFormatID == atmosFormat) return true;
    }
    return false;
}

static void registerAtmosDecoder(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        const AudioComponentDescription decoder = {
            .componentType = kAudioDecoderComponentType,
            .componentSubType = atmosFormat,
            .componentManufacturer = 'appl',
            .componentFlags = kAudioComponentFlag_SandboxSafe
        };
        if (AudioComponentFindNext(NULL, &decoder)) return;

        // Register the same process-local decoder that AVPlayer loads for JOC.
        void *codecs = dlopen(
            "/System/Library/Components/AudioCodecs.component/Contents/MacOS/AudioCodecs",
            RTLD_LOCAL | RTLD_LAZY);
        if (!codecs) return;
        AudioComponentFactoryFunction factory =
            (AudioComponentFactoryFunction)dlsym(codecs, "ACAC3DecoderNewFactory");
        if (!factory || !AudioComponentRegister(&decoder, CFSTR(""), 0, factory)) {
            dlclose(codecs);
        }
        // A registered factory must remain loaded for the life of the process.
    });
}

static OSStatus setQueueProperty(AudioQueueRef queue, AudioQueuePropertyID property,
                                 const void *data, UInt32 size) {
    OSStatus status = AudioQueueSetProperty(queue, property, data, size);
    // AVFoundation creates the queue synchronously while we submit the first sample.
    if (status == noErr && submittingAtmos && property == 'q_sp') {
        AudioStreamBasicDescription format = {0};
        UInt32 formatSize = sizeof(format);
        if (AudioQueueGetProperty(queue, kAudioQueueProperty_StreamDescription,
                                 &format, &formatSize) == noErr &&
                format.mFormatID == atmosFormat) {
            // Match AVPlayer's BestAvailableContentType for a negotiated Atmos queue.
            const UInt32 dolbyAtmos = 3;
            AudioQueueSetProperty(queue, 'bact', &dolbyAtmos, sizeof(dolbyAtmos));
        }
    }
    return status;
}

__attribute__((used, section("__DATA,__interpose")))
static const struct {
    const void *replacement;
    const void *original;
} queueInterposer = { setQueueProperty, AudioQueueSetProperty };

@interface CortlandSpatial : NSObject
@property(nonatomic, strong) AVSampleBufferAudioRenderer *renderer;
@property(nonatomic, strong) AVSampleBufferRenderSynchronizer *clock;
@property(nonatomic, assign) CMAudioFormatDescriptionRef format;
@property(nonatomic, assign) bool atmos;
@end

@implementation CortlandSpatial
- (void)dealloc {
    [_clock setRate:0];
    [_renderer flush];
    if (_format != NULL) CFRelease(_format);
}
@end

void *cortland_spatial_open(const uint8_t *description, size_t size, float gain) {
    @autoreleasepool {
        if (@available(macOS 12.0, *)) {
            CMBlockBufferRef block = NULL;
            if (CMBlockBufferCreateWithMemoryBlock(kCFAllocatorDefault, NULL, size,
                    kCFAllocatorDefault, NULL, 0, size, kCMBlockBufferAssureMemoryNowFlag, &block)) {
                return NULL;
            }
            OSStatus status = CMBlockBufferReplaceDataBytes(description, block, 0, size);
            CMAudioFormatDescriptionRef format = NULL;
            if (status == noErr) {
                status = CMAudioFormatDescriptionCreateFromBigEndianSoundDescriptionBlockBuffer(
                    kCFAllocatorDefault, block, kCMSoundDescriptionFlavor_ISOFamily, &format);
            }
            CFRelease(block);
            if (status != noErr || format == NULL) return NULL;
            CortlandSpatial *output = [CortlandSpatial new];
            output.format = format;
            output.atmos = advertisesAtmos(format);
            if (output.atmos) registerAtmosDecoder();
            output.renderer = [AVSampleBufferAudioRenderer new];
            output.renderer.volume = gain;
            output.renderer.allowedAudioSpatializationFormats = AVAudioSpatializationFormatMultichannel;
            output.clock = [AVSampleBufferRenderSynchronizer new];
            output.clock.delaysRateChangeUntilHasSufficientMediaData = NO;
            [output.clock addRenderer:output.renderer];
            return (__bridge_retained void *)output;
        }
        return NULL;
    }
}

int32_t cortland_spatial_enqueue(void *handle, const uint8_t *bytes, uint32_t size, uint32_t frames,
                                 int32_t rate, int64_t pts, uint32_t trimStart, uint32_t trimEnd) {
    @autoreleasepool {
        CortlandSpatial *output = (__bridge CortlandSpatial *)handle;
        CMBlockBufferRef block = NULL;
        OSStatus status = CMBlockBufferCreateWithMemoryBlock(kCFAllocatorDefault, NULL, size,
            kCFAllocatorDefault, NULL, 0, size, kCMBlockBufferAssureMemoryNowFlag, &block);
        if (status != noErr) return status;
        status = CMBlockBufferReplaceDataBytes(bytes, block, 0, size);
        CMSampleBufferRef sample = NULL;
        if (status == noErr) {
            AudioStreamPacketDescription packet = { .mStartOffset = 0, .mVariableFramesInPacket = frames,
                .mDataByteSize = size };
            status = CMAudioSampleBufferCreateReadyWithPacketDescriptions(kCFAllocatorDefault, block,
                output.format, 1, CMTimeMake(pts, rate), &packet, &sample);
        }
        CFRelease(block);
        if (status != noErr) return status;
        if (trimStart > 0) {
            CFDictionaryRef time = CMTimeCopyAsDictionary(CMTimeMake(trimStart, rate), kCFAllocatorDefault);
            CMSetAttachment(sample, kCMSampleBufferAttachmentKey_TrimDurationAtStart,
                time, kCMAttachmentMode_ShouldPropagate);
            CFRelease(time);
        }
        if (trimEnd > 0) {
            CFDictionaryRef time = CMTimeCopyAsDictionary(CMTimeMake(trimEnd, rate), kCFAllocatorDefault);
            CMSetAttachment(sample, kCMSampleBufferAttachmentKey_TrimDurationAtEnd,
                time, kCMAttachmentMode_ShouldPropagate);
            CFRelease(time);
        }
        bool previous = submittingAtmos;
        submittingAtmos = output.atmos;
        [output.renderer enqueueSampleBuffer:sample];
        submittingAtmos = previous;
        CFRelease(sample);
        return noErr;
    }
}

bool cortland_spatial_ready(void *handle) {
    @autoreleasepool {
        CortlandSpatial *output = (__bridge CortlandSpatial *)handle;
        return output.renderer.isReadyForMoreMediaData;
    }
}

void cortland_set_thread_qos(bool interactive) {
    pthread_set_qos_class_self_np(
        interactive ? QOS_CLASS_USER_INTERACTIVE : QOS_CLASS_USER_INITIATED, 0);
}

int64_t cortland_spatial_position(void *handle, int32_t rate) {
    @autoreleasepool {
        CortlandSpatial *output = (__bridge CortlandSpatial *)handle;
        CMTime time = CMTimeConvertScale(output.clock.currentTime, rate, kCMTimeRoundingMethod_RoundTowardZero);
        return CMTIME_IS_NUMERIC(time) ? time.value : 0;
    }
}

void cortland_spatial_rate(void *handle, float rate, int64_t position, int32_t timescale) {
    @autoreleasepool {
        CortlandSpatial *output = (__bridge CortlandSpatial *)handle;
        if (position < 0) output.clock.rate = rate;
        else [output.clock setRate:rate time:CMTimeMake(position, timescale)];
    }
}

void cortland_spatial_volume(void *handle, float gain) {
    @autoreleasepool {
        CortlandSpatial *output = (__bridge CortlandSpatial *)handle;
        output.renderer.volume = gain;
    }
}

void cortland_spatial_reset(void *handle, float gain) {
    @autoreleasepool {
        CortlandSpatial *output = (__bridge CortlandSpatial *)handle;
        [output.clock setRate:0 time:kCMTimeZero];
        [output.renderer flush];
        output.renderer.volume = gain;
    }
}

int64_t cortland_spatial_error(void *handle) {
    @autoreleasepool {
        CortlandSpatial *output = (__bridge CortlandSpatial *)handle;
        if (output.renderer.status != AVQueuedSampleBufferRenderingStatusFailed) return 0;
        return output.renderer.error.code ?: -1;
    }
}

void cortland_spatial_close(void *handle) {
    @autoreleasepool {
        CFRelease((CFTypeRef)handle);
    }
}

bool cortland_spatial_route(void) {
    @autoreleasepool {
        if (@available(macOS 12.0, *)) {
            AudioObjectPropertyAddress address = {
                kAudioHardwarePropertyDefaultOutputDevice,
                kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain
            };
            AudioDeviceID device = kAudioObjectUnknown;
            UInt32 size = sizeof(device);
            if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, 0, NULL,
                                           &size, &device) || device == kAudioObjectUnknown) return false;

            // A surround layout can be exposed by HDMI and other multichannel devices.
            address.mSelector = kAudioDevicePropertyPreferredChannelLayout;
            address.mScope = kAudioDevicePropertyScopeOutput;
            if (AudioObjectGetPropertyDataSize(device, &address, 0, NULL, &size) == noErr &&
                size >= offsetof(AudioChannelLayout, mChannelDescriptions) && size <= 4096) {
                NSMutableData *storage = [NSMutableData dataWithLength:size];
                AudioChannelLayout *layout = storage.mutableBytes;
                if (AudioObjectGetPropertyData(device, &address, 0, NULL, &size, layout) == noErr) {
                    UInt32 count = AudioChannelLayoutTag_GetNumberOfChannels(layout->mChannelLayoutTag);
                    if (layout->mChannelLayoutTag == kAudioChannelLayoutTag_UseChannelDescriptions)
                        count = layout->mNumberChannelDescriptions;
                    if (layout->mChannelLayoutTag == kAudioChannelLayoutTag_UseChannelBitmap)
                        count = __builtin_popcount(layout->mChannelBitmap);
                    if (count > 2) return true;
                }
            }

            address.mSelector = kAudioDevicePropertyTransportType;
            address.mScope = kAudioObjectPropertyScopeGlobal;
            UInt32 transport = 0;
            size = sizeof(transport);
            if (AudioObjectGetPropertyData(device, &address, 0, NULL, &size, &transport)) return false;
            address.mSelector = kAudioObjectPropertyName;
            CFStringRef deviceName = NULL;
            size = sizeof(deviceName);
            if (AudioObjectGetPropertyData(device, &address, 0, NULL, &size, &deviceName) || !deviceName)
                return false;
            NSString *name = CFBridgingRelease(deviceName);
            if (transport == kAudioDeviceTransportTypeBuiltIn)
                return [name containsString:@"MacBook"] || [name containsString:@"iMac"];
            if (transport == kAudioDeviceTransportTypeUSB)
                return [name containsString:@"Studio Display"];
            if (transport == kAudioDeviceTransportTypeBluetooth ||
                transport == kAudioDeviceTransportTypeBluetoothLE)
                return [name containsString:@"AirPods"] || [name containsString:@"Beats"];
        }
        return false;
    }
}
