# 1. Why sample-exact matters

A trigger or a sample replacer fires a new sound for every drum hit in a close-mic track. If it
fires late, the new sound smears the original. One millisecond of delay is enough: the close mic
and the triggered sound filter each other, and the attack loses its punch.

## What goes wrong without it

DAW transient detectors work on loudness. They fire on a wrong sample, or they fire twice on one
hit, or they fire on another drum that leaks into the mic. Every one of these is audible.

## What Drum Spike does

Drum Spike finds every drum hit in a close-mic track. It puts one MIDI note and one spike on the
first sample of the attack of the hit. It does this per drum track, so a snare mic yields snare
hits and nothing else.

![A close-mic hit against a triggered sample fired 1 ms late; the smeared attack is visible.](img/01-why-sample-exact.png)

![The same hit with the trigger on the first sample of the attack; the two attacks line up.](img/01-attack-aligned.png)

## Install

Drum Spike comes as one installer, `Drum-Spike_<version>.pkg`, on the
[release page](https://github.com/Cherry-Blossom-Valley/drumspike/releases/latest). It is for a
Mac with Apple silicon. Double-click the file. On the Customize page, there are four choices.
All are on by default, and you can switch off each one alone:

- Drum Spike app (in /Applications)
- Plugin for Pro Tools (AAX)
- Plugin for VST3 hosts (for example LUNA)
- Plugin for Logic (AU)

The app works without the plugins. Each plugin works without the app.

To open the plugin in Pro Tools, select the drum tracks. Then choose Track > ARA Plugins >
Drum Spike.

To remove the app, move it to the Trash. To remove a plugin, delete its file:

- `DrumSpikeAra.aaxplugin` in `/Library/Application Support/Avid/Audio/Plug-Ins`
- `DrumSpikeAra.vst3` in `/Library/Audio/Plug-Ins/VST3`
- `DrumSpikeAra.component` in `/Library/Audio/Plug-Ins/Components`

Next: [bring in a session](02-add-tracks.md).
