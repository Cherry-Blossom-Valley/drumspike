# Drum Spike 0.10.9

Changes since 0.10.8:

### DAW plugin

- The analysis of a session with many drum tracks is faster. A DAW hands over the tracks one after the other; the plugin now keeps the result of the tracks that no cross-track rule can change, and does not analyse them again for each new track. The hits are the same as before (#953).
- A track with a changed audio file stays known while the plugin makes its record again. Before, the page could get "unknown track" for a moment (#949).
- The editor no longer reports missing page functions when the DAW sends a reload before the page is ready (#952).

### Agents and automation

- New helper `exportAll` for `agent_call`: an agent can export from the open window. The fine-tune skill uses it (#954).
- The MCP tool texts say for every command that changes the project that a save is necessary. The `agent_call` text names every helper (#954).
- `drumspike --version` works through the `drumspike` link. `drumspike help` names `--sid` and `--args` (#954).
- The agent documentation has a list of all 86 commands, the correct page-mode command and the correct order of the calls (#954).
