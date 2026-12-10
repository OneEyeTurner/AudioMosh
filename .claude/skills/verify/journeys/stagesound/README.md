# stagesound: what a guest hears of the stage

The app is a guest in a Queue room and owns no song. Three promises about the stage's sound, judged on the app's own recording against the reference that the host records at 100%.

- Every member may change the effects of a song that plays now.
- The level a member sets on the stage bar's speaker is that member's level for the stage in every mode. It holds when the stage moves to another member, and after the app quits and starts again. A new stream is never louder than it, not even in its first frame.
- Every queued song is levelled on its owner's device to -18 LUFS before it plays, so a quiet song and a loud one come out as loud.

## Steps

1. `stagesound.py tracks` writes four music-like WAVs: a quiet one (-34 LUFS), a loud one (-16 LUFS), a 24 s one and a last one. Each opens on a struck chord, its loudest hit, so a first frame at full level would show.
2. `mosh host --mode queue` records the stage at 100% as `stagesound-ref.wav`. The app joins as `tester` and records through `wav:` as `stagesound-app.wav`.
3. The app drags the stage level to 30%. No song is on stage yet, so the stage bar has no speaker and the drag is on Settings, Audio, Stage volume, which sets the same level.
4. ann queues the quiet song, bo the loud one, cy the 24 s one, each after the app has seen the line before it in the room's queue. The three songs take the stage in turn. For each the app reads the stage bar's slider.
5. On cy's song the app opens the Effects panel from the stage bar, picks Nightcore and reads the room's queue for the change. Shot `stagesound-effects`.
6. The app leaves once the queue is empty and quits. It starts again on the same key and so the same settings, joins with the same ticket and records as `stagesound-app2.wav`. dee queues the last song. Shot `stagesound-level`: the stage bar's slider at 30%.

## Checks

Each starts with `stagesound`, and its detail holds the measured number.

- Sources: the quiet and the loud song start 15 dB or more apart, and the quiet one's peak is less than 17 dB over its loudness, so the target is reachable.
- Count: the reference holds four stretches of sound, the app's first launch three and its second one, found by the silences between them (a silence of 0.1 s or more ends a track; the room leaves 0.3 s between two) and paired in order.
- Loudness: the reference's quiet and loud song, measured with `ffmpeg -filter_complex ebur128`, are within 2.0 LU.
- Level: for the quiet, the loud and the last song, the app's RMS over the song is 0.30 +- 0.03 of the reference's.
- First frame: the peak of the app's first 100 ms of each of those is at most 0.3 x 1.1 of the song's peak in the reference.
- Slider: the stage bar's speaker reads 30, with 30% beside it and 30 saved, on each of the four songs, which have three owners among the first three.
- Restart: the saved `stageLevel` and Settings' slider read 30 on the second launch, and the stage bar's on its song.
- Effects: the guest gets the Effects button on another member's song, picks Nightcore, and the room's queue shows speed 125. The song plays out in 92% of its length or less in the reference.

`python3 -I test_stagesound.py` tests the check on recordings it builds. It needs numpy and ffmpeg.

## Files

`stagesound-ref.wav`, `stagesound-app.wav`, `stagesound-app2.wav`, the four `stagesound-<song>.wav` songs, `stagesound-app.log` and `stagesound-again.log` (the two launches), `stagesound-host.log`, the `.err` files, `stagesound-effects.png` and `stagesound-level.png`.
