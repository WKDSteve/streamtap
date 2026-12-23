# Fixtures of streamtap-sink

## `seq-bframes-va.streamtap`, `seq-bframes-av.streamtap`

Recordings in the format of the extension's file target (`streamtap-sink replay` reads them), each with
`*.truth.json` beside it. They hold what the extension's hook (`extension/src/hook.js`) tapped in Chromium from a player
in sequence mode: audio and video with B-frames in one `SourceBuffer`, appended one fragment at a time, with the player
setting `timestampOffset` to 10 before fragment 0 and to 12 before fragment 2. Those values leave out the composition
offset. The truth is what the page read from the browser after each append: its own `timestampOffset` and the
buffered ranges. The test `sequence_mode_follows_the_offset_the_browser_reported` (`src/tests.rs`) uses both.

- `va`: video is the first track (`TESTS/sheets/fixtures/h264-bframes-aac-frag.mp4`).
- `av`: audio is the first track, with the same media (`aac-h264-bframes-frag.mp4`).

How they were made (2026-12-16, Chromium of the Claude desktop app, ffmpeg 9.0.2):

1. The media, 4 s of test picture and tone at 160x90, H.264 Main with 2 B-frames and no B-pyramid (the first frame
   presents 40 ms after its decode time), AAC at 48 kHz, fragmented at every second, no edit list:

   ```sh
   ffmpeg -f lavfi -i testsrc=size=160x90:rate=25 -f lavfi -i sine=frequency=440:sample_rate=48000 -t 4 \
     -map 0:v -map 1:a \
     -c:v libx264 -preset veryfast -profile:v main -g 25 -keyint_min 25 -sc_threshold 0 \
     -x264-params bframes=2:b-adapt=0:b-pyramid=none -pix_fmt yuv420p -c:a aac -b:a 32k \
     -movflags frag_keyframe+empty_moov+default_base_moof -frag_duration 1000000 \
     TESTS/sheets/fixtures/h264-bframes-aac-frag.mp4
   ```

   `aac-h264-bframes-frag.mp4` is the same command with `-map 1:a -map 0:v`.
2. `node tools/sheet-mse.mjs <folder>` (after `cargo build -p streamtap-sink`), then the pages `/seq-va?hook` and
   `/seq-av?hook` opened in Chromium. With `?hook` the page loads the hook itself (no extension) and the server writes
   `<folder>/seq-bframes-va.streamtap` and `.truth.json`. Each tapped append goes through the header the content
   script and the service worker make of it.

What they show: after a set `timestampOffset`, Chromium starts the group at the frame first in decode order over
both tracks. The sink's model of that frame (the first `trun` of the append) is off by 40 ms (`va`: video's
composition offset, but audio decodes first) or 37 ms (`av`). Without the browser's own offset, which the hook reads at
the next append, the mux overlapped the next fragment with this one ("partial overlap(s) kept"). The same page with
video only, with and without an edit list, matched the model (Chromium honours the edit list's `media_time`), so it
is not kept here.

Re-recorded 2026-12-16 with the hook that counts each append in the timescale of its first `traf`'s track (before, a
`va` append that began with audio carried the video timescale); the test now checks every row.

## `switch-low.mp4`, `switch-high.mp4`, `switch-audio.mp4`

Two qualities of one 8 s video (160x90 and 320x180, H.264 Main with 2 B-frames, a key frame and a fragment every
second) and its sound (AAC). The tests build captures from them in which the player changes the quality, and compare the
result of the mux picture by picture (`a_change_of_quality_is_joined_picture_by_picture`, `src/tests.rs`). Made with
ffmpeg 9.0.2:

```sh
for s in "low 160x90" "high 320x180"; do set -- $s
  ffmpeg -f lavfi -i testsrc=size=$2:rate=25 -t 8 -c:v libx264 -threads 1 -preset veryfast -crf 35 \
    -profile:v main -g 25 -keyint_min 25 -sc_threshold 0 -x264-params bframes=2:b-adapt=0:b-pyramid=none \
    -pix_fmt yuv420p -bitexact -movflags frag_keyframe+empty_moov+default_base_moof -use_editlist 0 switch-$1.mp4
done
ffmpeg -f lavfi -i sine=frequency=440:sample_rate=48000 -t 8 -c:a aac -b:a 32k -bitexact \
  -movflags empty_moov+default_base_moof -frag_duration 1000000 -use_editlist 0 switch-audio.mp4
```
