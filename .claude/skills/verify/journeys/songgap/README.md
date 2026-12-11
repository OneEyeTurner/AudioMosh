# songgap: the player stops between two songs

A member shares a music player live in a round robin room, with the hand-off on Pause. When the member's song ends and the turn passes on, the player must stop between that song and its next one. The room then hears the whole song that ended, nothing of the next song before the other member plays, and the next song from its start on the member's next turn.

No app runs. The journey judges the recording of a third member who only listens.

## Steps

1. `songgap.py tracks` writes two 10 s songs as FLAC files with a title and an artist, `First Light` and `Second Wind`. Each is a steady pilot tone (440 Hz, 660 Hz) and a tone that rises 300 Hz every second, so the pitch of the rising tone tells the position in the song. It also writes the other member's songs, a 220 Hz tone of 25 s and one of 4 s.
2. `mosh host --turns in-turn` is ada, who queues the 25 s tone and four 4 s tones. ada's first song holds the stage while the others join.
3. mpv plays the two songs in a loop into the journey's null sink, turned up through `loud_player`.
4. `mosh join --publish app:mpv --show-playing --handoff pause` is bo. The hand-off pauses mpv at once, because ada holds the stage.
5. `mosh join --output wav:` is cy, who shares nothing, so the turn never comes to cy. cy records `songgap-heard.wav`.
6. The room takes turns: ada's tone, a song from bo's player, ada's tone, the next song from bo's player. The journey waits until bo's fourth turn has run for 3 s, then stops the three peers. The recording holds three boundaries between two songs.

## Checks

Each starts with `songgap`. `songgap.py check` finds bo's turns in the recording by the pilot tones and reads the position of each from the rising tone. The detail holds the measured number.

- Turns: the recording holds three or more of bo's turns, so two or more boundaries between songs.
- Leak: after a song ends, the room hears 0.3 s or less of the player's next song before ada's tone starts.
- Start: on bo's next turn the first sound of the song is 0.3 s or less into it.
- End: each turn's last sound is 0.3 s or less before the song's end.
- Order: the turns play the two songs alternately.

`python3 -I test_songgap.py` tests the check on recordings it builds. It needs numpy.

## Files

`songgap-heard.wav`, `songgap-heard.png` (the recording's spectrogram with the measured numbers), the songs in `songgap-media/`, `songgap-other-long.wav` and `songgap-other.wav`, `songgap-host.log`, `songgap-mpv.log` and the `.err` files.
