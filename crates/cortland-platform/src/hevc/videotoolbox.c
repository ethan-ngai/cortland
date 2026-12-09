#include <CoreMedia/CoreMedia.h>
#include <CoreVideo/CoreVideo.h>
#include <VideoToolbox/VideoToolbox.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    CVPixelBufferRef pixels;
    int64_t pts;
    int64_t duration;
} Frame;

typedef struct {
    VTDecompressionSessionRef session;
    CMVideoFormatDescriptionRef format;
    int32_t timescale;
} Decoder;

static void output(void *context, void *sample, OSStatus status,
                   VTDecodeInfoFlags flags, CVImageBufferRef image,
                   CMTime pts, CMTime duration) {
    Decoder *decoder = context;
    Frame *frame = sample;
    if (status || (flags & kVTDecodeInfo_FrameDropped) || !image ||
        CVPixelBufferGetPixelFormatType(image) != kCVPixelFormatType_32BGRA ||
        !CMTIME_IS_NUMERIC(pts) || !CMTIME_IS_NUMERIC(duration))
        return;
    *frame = (Frame){
        CVPixelBufferRetain(image),
        CMTimeConvertScale(pts, decoder->timescale, kCMTimeRoundingMethod_Default).value,
        CMTimeConvertScale(duration, decoder->timescale, kCMTimeRoundingMethod_Default).value,
    };
}

void cortland_hevc_close(Decoder *decoder) {
    if (decoder->session) {
        VTDecompressionSessionInvalidate(decoder->session);
        CFRelease(decoder->session);
    }
    if (decoder->format)
        CFRelease(decoder->format);
    free(decoder);
}

Decoder *cortland_hevc_open(const uint8_t *const *parameters, const size_t *sizes,
                           size_t count, uint8_t nal_length, int32_t timescale,
                           uint32_t max_long, uint32_t max_short) {
    Decoder *decoder = calloc(1, sizeof(*decoder));
    if (!decoder)
        return NULL;
    decoder->timescale = timescale;
    if (CMVideoFormatDescriptionCreateFromHEVCParameterSets(
            NULL, count, parameters, sizes, nal_length, NULL, &decoder->format))
        goto fail;

    CMVideoDimensions size = CMVideoFormatDescriptionGetDimensions(decoder->format);
    if (size.width <= 0 || size.height <= 0 ||
        (uint32_t)size.width > max_long || (uint32_t)size.height > max_long ||
        ((uint32_t)size.width > max_short && (uint32_t)size.height > max_short))
        goto fail;

    const void *spec_key = kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder;
    const void *spec_value = kCFBooleanTrue;
    CFDictionaryRef spec = CFDictionaryCreate(NULL, &spec_key, &spec_value, 1,
                                              &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    int32_t pixel_format = kCVPixelFormatType_32BGRA;
    CFNumberRef format = CFNumberCreate(NULL, kCFNumberSInt32Type, &pixel_format);
    const void *pixel_key = kCVPixelBufferPixelFormatTypeKey;
    const void *pixel_value = format;
    CFDictionaryRef attributes = format ? CFDictionaryCreate(
        NULL, &pixel_key, &pixel_value, 1, &kCFTypeDictionaryKeyCallBacks,
        &kCFTypeDictionaryValueCallBacks) : NULL;
    VTDecompressionOutputCallbackRecord callback = { output, decoder };
    OSStatus status = spec && attributes
        ? VTDecompressionSessionCreate(NULL, decoder->format, spec, attributes,
                                       &callback, &decoder->session)
        : -1;
    if (spec)
        CFRelease(spec);
    if (attributes)
        CFRelease(attributes);
    if (format)
        CFRelease(format);
    if (status)
        goto fail;

    CFTypeRef accelerated = NULL;
    status = VTSessionCopyProperty(decoder->session,
        kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder, NULL, &accelerated);
    bool hardware = !status && accelerated == kCFBooleanTrue;
    if (accelerated)
        CFRelease(accelerated);
    if (hardware)
        return decoder;

fail:
    cortland_hevc_close(decoder);
    return NULL;
}

bool cortland_hevc_submit(Decoder *decoder, const uint8_t *bytes, size_t length,
                          int64_t dts, int64_t pts, uint32_t duration, Frame *frame) {
    CMBlockBufferRef data = NULL;
    CMSampleBufferRef sample = NULL;
    OSStatus status = CMBlockBufferCreateWithMemoryBlock(
        NULL, NULL, length, kCFAllocatorDefault, NULL, 0, length,
        kCMBlockBufferAssureMemoryNowFlag, &data);
    if (!status)
        status = CMBlockBufferReplaceDataBytes(bytes, data, 0, length);
    CMSampleTimingInfo timing = {
        CMTimeMake(duration, decoder->timescale),
        CMTimeMake(pts, decoder->timescale),
        CMTimeMake(dts, decoder->timescale),
    };
    if (!status)
        status = CMSampleBufferCreateReady(NULL, data, decoder->format, 1, 1,
                                          &timing, 1, &length, &sample);
    VTDecodeInfoFlags info = 0;
    *frame = (Frame){0};
    // Both decode flags clear: VideoToolbox finishes the callback before returning.
    if (!status)
        status = VTDecompressionSessionDecodeFrame(decoder->session, sample, 0, frame, &info);
    if (sample)
        CFRelease(sample);
    if (data)
        CFRelease(data);
    if (!status && !(info & kVTDecodeInfo_FrameDropped) && frame->pixels)
        return true;
    if (frame->pixels)
        CVPixelBufferRelease(frame->pixels);
    return false;
}

bool cortland_hevc_copy(CVPixelBufferRef image, uint8_t *target, size_t length) {
    size_t width = CVPixelBufferGetWidth(image);
    size_t height = CVPixelBufferGetHeight(image);
    if (!width || width > length / 4 || height != length / (width * 4) ||
        length % (width * 4) || CVPixelBufferLockBaseAddress(image, kCVPixelBufferLock_ReadOnly))
        return false;
    size_t row = width * 4;
    size_t stride = CVPixelBufferGetBytesPerRow(image);
    const uint8_t *source = CVPixelBufferGetBaseAddress(image);
    bool valid = source && stride >= row;
    if (valid) {
        for (size_t y = 0; y < height; ++y)
            memcpy(&target[y * row], &source[y * stride], row);
    }
    CVPixelBufferUnlockBaseAddress(image, kCVPixelBufferLock_ReadOnly);
    return valid;
}
