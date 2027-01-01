# Screen recording: the DAW plugin in Pro Tools

The recorded tutorial for the landing page: Drum Spike as an ARA plugin in Pro Tools, from the
drum tracks to aligned MIDI and spike audio. The picture was recorded on 2027-01-01; the narration
and the cut are open.

Narration for `tools/media/tts.py` (one `##` per scene; `>` lines are the steps and the picture,
not spoken). Target length: about 110 s. It follows the recording standard
(`docs/product/recording-standard.md`: zoom to the action, a visible pointer, keys and menu
items on screen, the result holds).

How this recording differs from the other ones:
- It is a real screen recording of Pro Tools, made by hand steps, not a run of
  `tools/media/record.py`. The drags out of the plugin are real drags.
- The session is a drum performance made for public use with a drum instrument: the microphone
  channels with bleed, 48 kHz, 37 s, 120 BPM, neutral track names ("Kick", "Snare", "Hi-Hat",
  "Overheads").
- Only Pro Tools with the plugin in its lower area is in the picture: no other application, no
  menu bar extras, no path, no account name, no other session name.
- The plugin area takes more than half of the window in the scenes that work in the plugin. It is
  smaller in the delivery scenes, where six tracks must be in view.
- Key and pointer overlays are added in the cut where the live picture does not show them.

Facts of the picture, confirmed at the take:
- Pro Tools offers the plugin in the menu Track > ARA Plugins > Drum Spike, for the selected tracks.
- The roles of "Kick" and "Snare" come out right with no hand step.
- A row has three handles: MIDI, spikes and audio spike. The audio spike needs one press to
  prepare its file. The chooser of the top handle lists MIDI, Merged MIDI, Spikes, Audio spikes.
- The drops go to a MIDI track and to an audio track, at the start of the session. A drop a few
  pixels later lands on the next grid line, and the notes are late by that step.
- At 120 BPM the MIDI note starts about 2 samples after the hit (the tick grid of the file); the
  audio spike starts on the sample of the hit.

## s01-session

> Pro Tools, Edit window: the audio tracks "Kick", "Snare", "Hi-Hat" and "Overheads" with their waveforms, the whole recording in view. The pointer rests. Hold 2 s.

A drum recording in Pro Tools, with a kick track and a snare track. You want a sample trigger for each hit, and it must sit on the hit, not near it.

## s02-add

> The pointer selects the tracks Kick and Snare and opens Track > ARA Plugins > Drum Spike (the menu item stays on screen for 1 s). The Drum Spike area opens in the lower half of Pro Tools: two rows, Kick and Snare, with their waveforms and hit lines. Hold 1.5 s.

Add Drum Spike to both tracks as an ARA plugin. It reads the audio from Pro Tools by itself and finds the hits. There is no export and no import, and no threshold to set first.

## s03-step

> In the Drum Spike area: click the Kick row. Press `Tab` four times, one press per second; the key overlay shows `Tab`. Each press selects the next hit, and the cursor of Pro Tools follows. Then zoom in (`T`, one press per second) on the kick hit until single samples show: the flat line, the hit line on its last sample, the stroke after it. Hold 2 s.

Step through the hits with Tab. Zoom in on one of them: each hit sits on the last quiet sample before the stroke starts. That is the place a sample trigger needs.

## s04-fix

> Two corrections on the Snare row. First: `D` jumps to a doubtful mark (a diamond; the info line gives the reason: very soft, a ghost note). Zoom in to about 1 s around it; `Delete` removes it, the mark is gone and the count goes from 143 to 142. Hold 1.5 s. Second: `Tab` to the next snare hit, zoom in to single samples; `Left` three times moves the hit line one sample per press, `Right` three times puts it back on the start of the stroke. The key overlay shows the keys. Hold 1.5 s.

The detection is right almost always. A mark that it is not sure about gets a diamond. Press D to go to such a mark, and Delete to remove it if you do not want it. The arrow keys move a hit by one sample. Every step can be undone.

## s05-drag-midi

> Six tracks in view: Kick, Kick MIDI, Kick Spike, Snare, Snare MIDI, Snare Spike; the Drum Spike area below them. Press the MIDI handle of the Kick row: the hint "Drop at the session start" shows while the button is down. Drag to the start of the empty track "Kick MIDI". Drop. A MIDI clip appears from the session start. Repeat for Snare, at normal speed. Hold 1.5 s.

Now the delivery. Take the handle of the kick and drag it onto a track in Pro Tools, at the start of the session. That is the MIDI: one note per hit, with the velocity of the stroke.

## s06-drag-spike

> Open the chooser of the top handle and pick "Audio spikes" (the menu stays on screen for 1 s). Press the audio spike handle of the Kick row one time: the file is prepared, the handle shows ready. Drag it to the start of the audio track "Kick Spike". A WAV clip appears: silence with one short spike per hit. Repeat for Snare. Hold 1.5 s.

The row also delivers spike audio: a WAV file with one short spike on every hit. Use it where a plugin is triggered by audio, not by MIDI.

## s07-aligned

> Pro Tools Edit window, the rows under each other: Kick audio, Kick MIDI, Kick spike audio, and the same for Snare below. Zoom in on one kick hit with the zoom button of Pro Tools (one step per second) until single samples show. The start of the stroke, the start of the MIDI note and the spike stand on one vertical line. Hold 2.5 s.

Zoom in, in Pro Tools, as far as it goes. The stroke on the drum track, the MIDI note and the spike start at the same place. Not a millisecond early, not a millisecond late.

## s08-end

> Zoom out to the whole session: the drum tracks with their MIDI and spike tracks below. Then the Drum Spike mark with the line "Free and open source · drumspike.cherry-blossom-valley.com". Hold 2.5 s.

Drum Spike is free and open source. One installer brings the app and the plugin for Pro Tools, for VST3 hosts and for Logic.
