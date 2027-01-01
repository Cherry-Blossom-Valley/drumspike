# Screen recording: the DAW plugin in Pro Tools

The recorded tutorial for the landing page: Drum Spike as an ARA plugin in Pro Tools, from the
drum tracks to aligned MIDI and spike audio. DRAFT for the owner's review; nothing is recorded yet.

Narration for `tools/media/tts.py` (one `##` per scene; `>` lines are the steps and the picture,
not spoken). Target length: about 110 s. It follows the recording standard
(`docs/product/recording-standard.md`: zoom to the action, a visible pointer, keys and menu
items on screen, the result holds).

How this recording differs from the other ones:
- It is a real screen recording of Pro Tools, made by hand steps, not a run of
  `tools/media/record.py`. The drags out of the plugin window are real drags.
- The session is a new drum recording that the owner made for public use: a kick track and a
  snare track, 48 kHz, 30 to 60 s, neutral track names ("Kick", "Snare").
- Only Pro Tools and the plugin window are in the picture: no other application, no menu bar
  extras, no path, no account name, no other session name.
- Key and pointer overlays are added in the cut where the live picture does not show them.

To confirm at the dry run, before the take (each is a fact of the picture, not of the narration):
- the exact place where Pro Tools offers Drum Spike for a track, as the released build shows it;
- that the roles of "Kick" and "Snare" come out right without a hand step; if not, s02 gets one
  more step (set the role) and one more sentence;
- the hits that s04 corrects: one hit to nudge and one hit to delete or add, picked from the
  owner's recording, with their times;
- the names that the handle shows for its three kinds, word for word;
- the track types in Pro Tools that take the drops (an instrument or MIDI track, an audio track).

## s01-session

> Pro Tools, Edit window: the two audio tracks "Kick" and "Snare" with their waveforms, the whole recording in view. The pointer rests. Hold 2 s.

Two drum tracks in Pro Tools: a kick and a snare. You want a sample trigger for each hit, and it must sit on the hit, not near it.

## s02-add

> The pointer selects both tracks and adds Drum Spike as the ARA plugin (the menu item stays on screen for 1 s). The Drum Spike window opens in Pro Tools: two rows, Kick and Snare, each with a state that runs from reading to analyzing to a hit count. Hold on the two hit counts for 1.5 s.

Add Drum Spike to both tracks as an ARA plugin. It reads the audio from Pro Tools by itself and finds the hits. There is no export and no import, and no threshold to set first.

## s03-step

> In the Drum Spike window: click the Kick row. Press `Tab` four times, one press per second; the key overlay shows `Tab`. Each press selects the next hit, the view follows. Then zoom in (`T`, three presses) on one kick hit until single samples show: the flat line, the hit line on its last sample, the stroke after it. Hold 2 s.

Step through the hits with Tab. Zoom in on one of them: each hit sits on the last quiet sample before the stroke starts. That is the place a sample trigger needs.

## s04-fix

> Two corrections on the Snare row, each zoomed to about 500 ms around the hit. First: a hit that sits a few samples late; `Left` moves it by one sample per press, the key overlay shows `Left`, the hit line lands on the start of the stroke. Hold 1.5 s. Second: a mark on a soft bleed of the kick; `Delete` removes it, the mark is gone. Hold 1.5 s.

The detection is right almost always. Where it is not, you correct it with the keyboard. The arrow keys move a hit by one sample. Delete removes a hit that is no drum stroke, and H adds one at the playhead. Every step can be undone.

## s05-drag-midi

> The Drum Spike window next to the Pro Tools Edit window. The handle of the Kick row shows its kind MIDI and the state ready. Press the handle: the drop hint shows while the button is down. Drag to the start of an empty instrument track in Pro Tools; the pointer draws the drag line. Drop. A MIDI clip appears from the session start. Repeat for Snare, at normal speed. Hold 1.5 s.

Now the delivery. Take the handle of the kick and drag it onto a track in Pro Tools, at the start of the session. That is the MIDI: one note per hit, with the velocity of the stroke.

## s06-drag-spike

> Open the chooser of the handle, pick the spike audio kind (the menu stays on screen for 1 s). Drag the handle onto a new audio track at the session start. A WAV clip appears: silence with one short spike per hit. Repeat for Snare. Hold 1.5 s.

The same handle also delivers spike audio: a WAV file with one short spike on every hit. Use it where a plugin is triggered by audio, not by MIDI.

## s07-aligned

> Pro Tools Edit window, four rows under each other: Kick audio, Kick MIDI, Kick spike audio, and the same for Snare below. Zoom in on one kick hit in three steps (1 s each) until single samples show. The start of the stroke, the start of the MIDI note and the spike stand on one vertical line. Hold 2.5 s. Then the same for one snare hit, hold 2 s.

Zoom in, in Pro Tools, as far as it goes. The stroke on the drum track, the MIDI note and the spike start at the same place. Not a millisecond early, not a millisecond late.

## s08-end

> Zoom out to the whole session: the drum tracks with their MIDI and spike tracks below. Then the Drum Spike mark with the line "Free and open source · drumspike.cherry-blossom-valley.com". Hold 2.5 s.

Drum Spike is free and open source. One installer brings the app and the plugin for Pro Tools, for VST3 hosts and for Logic.
