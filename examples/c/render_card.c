/*
 * Copyright (c) 2026 Xue Studios LLC
 * SPDX-License-Identifier: Apache-2.0
 *
 * Minimal C example: open a single .oim.png card and render localized PNGs
 * for every embedded language with zero WebView / browser dependency.
 */

#include "oim.h"
#include <stdio.h>
#include <stdlib.h>

static uint8_t* read_all(const char* path, size_t* out_len) {
    FILE* f = fopen(path, "rb");
    if (!f) return NULL;
    fseek(f, 0, SEEK_END);
    long sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (sz <= 0) { fclose(f); return NULL; }
    uint8_t* buf = (uint8_t*)malloc((size_t)sz);
    if (!buf) { fclose(f); return NULL; }
    *out_len = fread(buf, 1, (size_t)sz, f);
    fclose(f);
    return buf;
}

int main(int argc, char** argv) {
    if (argc < 2) {
        fprintf(stderr, "Usage: %s <card.oim.png> [lang]\n", argv[0]);
        return 1;
    }
    const char* lang = argc >= 3 ? argv[2] : "es";

    size_t len = 0;
    uint8_t* bytes = read_all(argv[1], &len);
    if (!bytes) {
        fprintf(stderr, "Failed to read %s\n", argv[1]);
        return 1;
    }

    OimStatus status = OIM_OK;
    OimDoc* doc = oim_open_bytes(bytes, len, &status);
    free(bytes);
    if (!doc) {
        fprintf(stderr, "oim_open_bytes failed (status=%d)\n", status);
        return 1;
    }

    printf("Opened %ux%u OIM with %zu languages\n",
           oim_width(doc), oim_height(doc), oim_language_count(doc));

    uint8_t* png_out = NULL;
    size_t png_len = 0;
    status = oim_render_png(doc, lang, NULL, 0, 0, &png_out, &png_len);
    if (status == OIM_OK) {
        char out_path[128];
        snprintf(out_path, sizeof(out_path), "rendered_%s.png", lang);
        FILE* out = fopen(out_path, "wb");
        if (out) {
            fwrite(png_out, 1, png_len, out);
            fclose(out);
            printf("Wrote %s (%zu bytes)\n", out_path, png_len);
        }
        oim_free_buffer(png_out, png_len);
    } else {
        fprintf(stderr, "oim_render_png failed (status=%d)\n", status);
    }

    oim_free(doc);
    return status == OIM_OK ? 0 : 1;
}
