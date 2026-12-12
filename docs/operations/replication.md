# Replication between servers (P19, ADR-0017)

Status on 2026-12-08. What exists is **one primary and one replica**, with:

- asynchronous replication of the data;
- replication of the control plane;
- epochs and fencing;
- a manual promotion;
- an opt-in acknowledgement that waits for the replica (`LatticeLog-Ack: replicated`).

It is not a cluster. There is:

- no automatic failover or leader election;
- no quorum of more than one replica;
- no sharding.

Everything here ships in the open-source server binary. It needs no extra feature and no external service.

## Roles

Each server keeps its role in `data/ha.json`, written atomically. Once that file exists, it decides the role, not the
command-line flags.

| role | how a server gets it | accepts producers | accepts admin changes | runs jobs |
|---|---|---|---|---|
| `standalone` | default | yes | yes | all |
| `primary` | first start with `--replicate-to`, or `admin ha promote` | yes | yes | all |
| `replica` | first start with `--replica` (or `LATTICELOG_REPLICA=1`), or `ha rejoin` | no: `409 not_primary` | no: `409 not_primary`, except maintenance of its own copy | retention, compaction, verification; **not** backups, backup verification or restore tests |
| `fenced` | a newer primary exists | no: `409 fenced` | no: `409 fenced` | none |

A replica still accepts the maintenance of its own copy:

- `ha/…`
- `backups/verify`
- `verify`
- `erase`
- `retention`
- `compact`

The server refuses to start with a combination that would create two primaries or a chain:

- `--replica` together with `--replicate-to`;
- `--replica` on a former primary or a fenced server: run `ha rejoin` first;
- `--replicate-to` on a replica: promote it first.

## Setting up a pair

1. Add a token with the `replicate` scope and namespaces `["*"]` (required: a request with an epoch from any other
   token is refused) to the **replica's tokens file**. Managed tokens
   (`POST /v1/admin/tokens`) can never carry `replicate`.
2. Start the replica with `--replica`.
3. Start the primary with `--replicate-to https://replica:7400` and `LATTICELOG_REPLICA_TOKEN=<that secret>`.

Every replication request carries a `LatticeLog-Epoch` header, and the replica checks it:

- it refuses an older epoch with `409 stale_epoch`;
- it adopts a newer one;
- it accepts only the `replicate` scope on those requests.

The `replicate` token cannot write as a producer, and a producer's `ingest` token cannot pose as the primary.

**Upgrading an existing pair.** A replica started without `--replica` stays `standalone`. It keeps accepting
replication with an `ingest` token, as before, but there is no fencing and no control-plane replication. To get them:

1. Give the primary's token the `replicate` scope in the replica's tokens file.
2. Restart the replica with `--replica`.

## How it works

### Data

- For each namespace on the primary, a `Forwarder` (the same component applications use) reads the namespace's store.
  It sends it to the same namespace on the replica with ingest protocol v1. New namespaces are discovered every 2 s.
- Each namespace's cursor (`RUST-FORWARD-*.json`) is stored next to the primary's store. After a primary restart it
  resumes where it left off; the replica deduplicates whatever is resent.
- **Provenance**: the replica stores each record with two `ingest` context layers, the primary's and the original
  producer's. From that it learns up to which sequence it has received from each original producer. It keeps that
  across restarts (`INGEST-CHECKPOINT.json`, field `upstream`).

### Control plane

The primary sends its whole `control.json` with its revision number to `POST /v1/ha/control`. It sends it when the
revision changes, and at least every 30 s; after a failure it retries in 2 s. That covers:

- namespaces and their settings: description, quotas, legal hold, retention;
- managed tokens and their revocation;
- policies and job definitions.

The replica applies each change in its own copy:

- a namespace deleted on the primary is moved to the replica's own trash;
- recovered namespaces come back;
- purged namespaces are purged;
- a namespace deleted and purged between two pushes (so the push no longer names it) is deleted and purged too.

The primary purges a namespace only once the replica has applied its deletion: until then a purge (or the
`purge_trash` job) answers `409 replica_behind`, and is retried. While the replica is unreachable, deleted namespaces
stay in the primary's trash.

Legal holds are applied first, so a namespace the primary still holds is never removed. Pushes are applied one at a
time. If a namespace cannot be changed (a reader holds it open on Windows, for example), the replica applies the rest,
answers `409 control_partially_applied` and does not advance its revision; the next push tries again. A namespace that
was deleted on the primary is never reopened by replicated data. The replica keeps its own job statuses and trash paths, and records the revision it applied (`applied_revision`).

## Acknowledgements

| `LatticeLog-Ack` | the primary answers when | if it cannot |
|---|---|---|
| `fsync` (default) | the batch is durable on the primary's disk | error; the producer retries |
| `replicated` | the batch is durable on the primary **and** the replica confirmed it, up to the batch's last sequence. The ack is `ReplicatedConfirmed` with `replicated_through` | `503 replication_timeout` after `--replicated-ack-timeout` (default 10 s); the batch **is** durable on the primary. `409 replication_not_configured` on a server without a replica; `409 fenced` on a fenced server |

`replicated` costs at least one round trip to the replica on every batch. It is opt-in per request.

## Guarantees

| situation | result |
|---|---|
| A batch acknowledged with `fsync` | Does **not** wait for the replica. Until it is replicated, it lives only on the primary and in the producer's spool. |
| A batch acknowledged with `replicated` | It is on both servers' disks. Losing **one** of them loses none of it. Tested by killing the primary mid-stream: every confirmed record was on the replica. Losing both servers at once (same rack, same power) loses what neither still has, so this is not a zero-loss guarantee in general. |
| A `replicated` request answered with an error or timeout | The batch may or may not have been stored on either server. The producer retries; deduplication by producer and sequence makes the retry safe. |
| The primary fails and the replica is promoted | Producers resend from their cursors. The new primary drops what it already had and stores the rest. **Nothing duplicated, nothing lost**, as long as the producers' spools still hold what was only acknowledged with `fsync`. |
| The old primary comes back after a promotion | It is **fenced** and accepts nothing. See [Fencing](#fencing) below. |
| The replica fails | The primary keeps accepting with `fsync`. The lag grows and recovers when the replica returns. `replicated` answers `503`. |
| A network partition between primary and replica, and an operator promotes the replica | The old primary keeps accepting `fsync` batches until it learns of the newer epoch. It learns when its next data or control-plane request reaches the promoted server, or when it restarts. Those batches end up only on the old primary; `ha rejoin` reports how many. With `replicated`, the old primary cannot confirm anything once the promotion happened. |
| Privacy erasure (`/v1/admin/erase`) | **Not replicated**. Run it on the replica too. |
| Retention and compaction | Each server applies its own, with the policies replicated from the primary. |

## Fencing

A primary fences itself when it learns of a newer epoch:

- the replica answers `409 stale_epoch` to a data or control-plane request;
- at startup, it asks the replica's `GET /v1/ha/status` and finds a newer epoch there.

A fenced server stays fenced across restarts. It answers producers and admin changes with `409 fenced`, runs no jobs,
and reports a critical `fenced` alert in the console overview. Reads keep working, so its data can be inspected.

## Monitoring

- `GET /v1/admin/ha` (admin) and `latticelog-server admin ha status` show:
  - role, epoch and applied control revision;
  - the replication status per namespace;
  - the last control-plane error.
- `GET /v1/ha/status` (`replicate` token) is the short version the primary reads at startup.
- `GET /v1/health` (admin token) includes, per namespace, the replicated sequence, the forwarder state and the last
  error.
- `latticelog_replication_lag_records{namespace=…}` in `/metrics`. Suggested alert: lag > 0 for 5 min, or growing for
  15 min.
- The console's **Availability** section shows the role, epoch, replicated ack setting and replication table. It
  offers **Promote to primary…** on a replica.

## Failover (runbook)

1. Confirm that the primary is not coming back soon. If it does come back, there is nothing to do: it resumes on its
   own.
2. Promote the replica. Either:
   - `latticelog-server admin ha promote --confirm promote`;
   - `POST /v1/admin/ha/promote?confirm=promote`;
   - the console's **Promote to primary…**.

   The epoch goes up by one; the action is audited as `ha.promote`.
3. Point the producers at the new primary (DNS or configuration). Their `Forwarder`s resend whatever is still
   unacknowledged; the new primary deduplicates.
4. What the old primary acknowledged with `fsync` but never replicated is **only recoverable** from the producers'
   spools, or from the old primary's disk (step 5). The producers' local retention must cover at least the detection
   and switch time.
5. When the old primary comes back, it is fenced: on its first contact with the promoted server, or at startup. To
   reuse it as the new replica:
   1. Stop it.
   2. Run `latticelog-server ha rejoin --data <dir>`. It refuses while a server holds the directory
      (`data/server.lock`). It moves `ns/` aside to `rejoined-<stamp>/` (nothing is deleted). It prints, per
      namespace, how many records it holds that the replica had **not** confirmed (`not_replicated`; a namespace
      never replicated counts in full), writes the same report to `rejoined-<stamp>/REJOIN.json`, removes the managed
      tokens (the new primary sends its own), and sets its role to `replica`.
   3. Start it with `--replica`. Restart the new primary with `--replicate-to` pointing at it: it sends everything
      again.
6. If `not_replicated` is not zero, those records are in `rejoined-<stamp>/`. Read them with the usual tools and
   re-ingest what is needed, or archive the directory.

## Automatic failover with a witness (ADR-0017, 2026-12-11)

Three servers on three hosts. The witness needs a tokens file with a `replicate` token for every namespace (`*`); the
primary and the replica present it as `LATTICELOG_WITNESS_TOKEN`.

```sh
# host C: the witness (it stores only witness/witness.json)
latticelog-server serve --data /var/lib/latticelog-witness --tokens tokens.json --witness-server --listen https://0.0.0.0:7400
# host B: the replica, which takes over on its own
LATTICELOG_WITNESS_TOKEN=... latticelog-server serve --data ... --replica --auto-failover --witness https://witness:7400
# host A: the primary
LATTICELOG_REPLICA_TOKEN=... LATTICELOG_WITNESS_TOKEN=... latticelog-server serve --data ... \
  --replicate-to https://replica:7400 --witness https://witness:7400 [--lease-ttl 10s]
```

- The primary writes only while it holds its lease. When it cannot renew it, it answers `503 lease_lost` (producers
  retry) and starts no job.
- Once the primary's lease has run out at the witness, the replica is promoted with the next epoch (audit
  `ha.failover`, `promoted_by: automatic` in `GET /v1/admin/ha`). The old primary is fenced when it reaches the
  witness or the replica; reuse it with `ha rejoin` (steps 5 and 6 above).
- Without the witness, nothing is promoted and the primary stops writing. Writing resumes when the witness is back: it
  keeps its state on disk and waits one lease time before it changes the holder.
- `admin ha promote` goes through the witness too: it is refused while the primary's lease runs.
- Producers are not redirected. List both servers in the producers' configuration, or put them behind a load
  balancer that checks `/v1/health`.
- Expect about 1.3 lease times between a primary failure and the replica accepting writes. With `fsync`, a failover
  loses what the replica had not received (see Guarantees).

## What is missing before this can be called a cluster (P19/P20)

These are not done:

- a replicated witness (one witness is a single point of unavailability, not of inconsistency);
- more than one replica and a quorum ack;
- shards and a router (T02–T03) and shard movement (T10);
- measured scaling to N nodes (T15);

Partition tests cover a killed primary, a returning old primary, an asymmetric partition (primary cut from the witness
only) and a stopped witness. They do not cover packet loss or slow links.
