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

## Limits

The table holds only the files of one restore call. If a host restores a follower in one call and its renamed
leader in a later call, the follow keeps the old name. Row heights are document data keyed by track name; this
change does not map them.
