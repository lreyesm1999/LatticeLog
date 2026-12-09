# Event contract compatibility (P01-T06)

An event contract is `EventDescriptor{id, name, version, severity, template?, fields[name, kind, sensitivity]}`.

| change | compatible within the same version? |
|---|---|
| Add description / fix template wording that keeps placeholders | yes |
| Add a field at the end | **no** — bump `version` (readers keyed by `(id, version)` must not see two shapes) |
| Remove, rename or reorder a field | no — bump `version` |
| Change a field kind | no — bump `version` |
| Change sensitivity to a stricter level | yes (safer); to a weaker level: no, needs review |
| Change event name for an id | never; create a new id |

Producers must keep one contract per `(id, version)`. Every segment embeds the descriptors it uses so historical files
remain decodable after contracts change. Values whose kind differs from the declared field kind retain their original tag.
