# M922: the track names that a restore gives

Ticket #922. A restore can give a track another name than the archive holds, and a restored file can have no
result yet. Both lost or broke settings.

## Names inside the settings

`service::map_track_names` is the one list of the places where stored settings hold a track name:

- `follows`: the leader of a follower.
- `learn.row[].from`: the audio file that a Learn copy came from.

A new setting that holds a track name goes into this function. `layer` and `sampler` hold file paths, no track
names.

The plugin restore (`restore_archive`) makes one table, archive name to project name:

- each restored file, with and without a result;
- each file that the project keeps because it is live (its name of now can differ).

It maps the settings after it has seen all files, because a follower can come before its leader. Each
reference is mapped once. `DocService::restore_with` maps with the same function when the service renames a
track (a round made a track after the call of the host).

## A restored file with no result

It has no track until its first round, so a store finds nothing under a track name. The store now takes the
entry that the restore kept by source (`kept_seq`). The entry goes away with the first round that has a track
for the file, as before.

## Several restore calls (#927)

A host can restore a follower and its leader in two calls, in each order. The document keeps a memory for this
(`RestoreMemory`). It is not in the archive.

- Leader first: a file that this call does not restore, but that has a name in the project, goes into the table
  (the files are matched by persistent ID).
- Follower first: the call keeps each name whose file no call has restored (`PendingRef`). The call that restores
  that file changes the name, in the document and in the project (`DocService::fix_refs`).
- A restored file with no result has no track. The memory keeps its track name, and a store writes it.

A restore with no live track and no round starts a new memory.

## Limits

A name that the user sets between the two calls, and that is equal to a waiting name, changes too. Row heights are document data keyed by track name; this
change does not map them.
