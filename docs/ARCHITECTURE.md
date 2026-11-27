# Architecture

Pulse HTTP is a single Rust desktop application. The event loop owns UI state
and draws through eframe with the Glow renderer. It sends snapshots to
workers and applies results from worker events. A worker can ask eframe to
repaint after posting an event. Idle rendering does not use a polling loop.

## HTTP lifecycle

1. The editor snapshots a request, tab ID, run ID and network options.
2. The network worker uses a Tokio runtime with one request at a time. A
   reqwest Client is reused while the connect timeout setting is unchanged.
3. A single deadline covers redirects and response reading. A cancellation
   signal can interrupt both waiting for headers and reading chunks.
4. Each terminal event carries the matching tab ID and run ID. A late result
   cannot replace the active draft or a response belonging to a new run.
5. After Cancel, at most one replacement request can wait for the old run to
   stop. Closing a tab cancels its active run and clears its queued send.

An HTTP error status is still a response. A transport error before headers
has no status. An error while reading the body preserves status, headers, and
the bytes already captured. The elapsed time is measured with a monotonic
clock, independently of the system date.

## Body handling

Uploads open regular files on the worker and stream bytes through reqwest.
The editor keeps ordered rows and their enabled flags. The engine owns
framing headers and the multipart boundary.

Responses are consumed a chunk at a time. Retained body bytes and cached
views share the application response budget. A preview may be smaller than
the captured body. Raw, pretty, and hex views are prepared off the UI thread.
The viewer draws visible rows, and long rows are broken on character boundaries.
Search runs off the UI thread and discards results for replaced responses.

Send & Download streams to a private staging directory beside the destination.
The final name becomes visible after the file is flushed, without overwriting
an existing file. Failure or cancellation removes the staging file. Saving a
fully retained response copies those bytes without sending another request.

A private journal in `XDG_STATE_HOME/pulse-http/downloads` records the identity
and location of the parent directory before staging begins. A background
worker on startup checks the journal and removes interrupted staging files.
It skips active downloads and keeps records for unavailable destinations.

## Ownership boundaries

Request building and the HTTP engine are in the library so loopback integration
tests can exercise the same code paths as the desktop worker. The app owns
tab selection, drafts, queued jobs, and result presentation. Storage,
settings, export and secret access will have their own boundaries as those
features are added.
