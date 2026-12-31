# Drum Spike 0.10.17

Changes since 0.10.16:

### DAW plugin

- The plugin offers the clean short names "Drum Spike" and "DrumSpike" to a host with a narrow name field, before the generated short forms (#998).
- In a low plugin view the track rows are compact when they do not all fit: one header line and two low lanes, with the role in the tooltip. The stored row heights stay (#999).

### Internal

- The plugin gate can run only the stages that a change can reach (`./check.sh affected`), and every run prints the time of each stage (#1000).
- Four gate stages that no run order had are in the full run (#1000).
