/*
 * Copyright (c) 2026 Xue Studios LLC
 * SPDX-License-Identifier: Apache-2.0
 *
 * OIM Native SDK (liboim) — C ABI header
 * Render signed, multilingual .oim.png images directly to RGBA8 or PNG
 * with zero WebView / browser dependency.
 */

#ifndef OIM_NATIVE_H
#define OIM_NATIVE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef enum OimStatus {
    OIM_OK = 0,
    OIM_ERR_NULL_PTR = 1,
    OIM_ERR_NOT_OIM = 2,
    OIM_ERR_CORRUPT = 3,
    OIM_ERR_REFUSED = 4,
    OIM_ERR_INVALID_CANVAS = 5,
    OIM_ERR_BUFFER_TOO_SMALL = 6,
    OIM_ERR_ENCODE = 7
} OimStatus;

typedef struct OimDoc OimDoc;

/**
 * Open and cryptographically verify an .oim.png file from memory.
 * Refuses tampered files (returns NULL with *out_status = OIM_ERR_REFUSED).
 * An unsigned file opens as its plain picture, with none of its layers.
 */
OimDoc* oim_open_bytes(const uint8_t* data, size_t len, OimStatus* out_status);

/**
 * Open an .oim.png file without refusing unsigned or unverified files.
 */
OimDoc* oim_open_bytes_unverified(const uint8_t* data, size_t len, OimStatus* out_status);

/** Free a document handle returned by oim_open_bytes*. Safe with NULL. */
void oim_free(OimDoc* doc);

/** Native canvas width in pixels. */
uint32_t oim_width(const OimDoc* doc);

/** Native canvas height in pixels. */
uint32_t oim_height(const OimDoc* doc);

/** Number of languages declared in the document. */
size_t oim_language_count(const OimDoc* doc);

/** Borrowed NUL-terminated language tag at index (valid until oim_free). */
const char* oim_language_at(const OimDoc* doc, size_t index);

/**
 * Render the document into a caller-allocated straight RGBA8 buffer
 * (width * height * 4 bytes).
 *
 * Pass width=0 / height=0 for native canvas dimensions.
 * Pass lang=NULL / palette=NULL for document defaults.
 */
OimStatus oim_render_rgba(
    const OimDoc* doc,
    const char* lang,
    const char* palette,
    uint32_t width,
    uint32_t height,
    uint8_t* out_rgba,
    size_t out_rgba_len
);

/**
 * Render the document into a newly allocated PNG buffer.
 * Release the returned buffer with oim_free_buffer(*out_ptr, *out_len).
 */
OimStatus oim_render_png(
    const OimDoc* doc,
    const char* lang,
    const char* palette,
    uint32_t width,
    uint32_t height,
    uint8_t** out_ptr,
    size_t* out_len
);

/** Release a buffer allocated by oim_render_png. Safe with NULL. */
void oim_free_buffer(uint8_t* ptr, size_t len);

/** Returns 1 if the document contains animation tracks, 0 otherwise. */
int32_t oim_has_animations(const OimDoc* doc);

/**
 * Render the document at animation timestamp time_ms into a caller-allocated
 * straight RGBA8 buffer (width * height * 4 bytes).
 */
OimStatus oim_render_rgba_at(
    const OimDoc* doc,
    const char* lang,
    const char* palette,
    uint32_t width,
    uint32_t height,
    double time_ms,
    uint8_t* out_rgba,
    size_t out_rgba_len
);

/**
 * Hit-test (x, y) in native canvas pixel coordinates.
 * Returns a newly allocated NUL-terminated layer ID (free with oim_free_string), or NULL.
 */
char* oim_hit_test(const OimDoc* doc, float x, float y, int32_t interactive_only);

/** Release a string returned by oim_hit_test. Safe with NULL. */
void oim_free_string(char* ptr);

#ifdef __cplusplus
}
#endif

#endif /* OIM_NATIVE_H */
