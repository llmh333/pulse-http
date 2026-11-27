# Performance

Record measurements on Ubuntu 24.04 x86_64 with the actual compositor, GPU,
driver, viewport scale, toolchain and build profile. Measure X11 smoke
separately from the Wayland release targets.

| Metric | Target | Method |
| --- | --- | --- |
| Release file size | ≤ 20 MiB | Byte size before packaging. |
| Idle PSS | ≤ 80 MiB, prefer ≤ 50 MiB | Linux procfs after warm-up, also after repeated requests. |
| Idle CPU | ≤ 1% of one core | Process CPU deltas over 30 seconds with a visible idle window. |
| Startup p95 | ≤ 1 s | At least 30 launches to an interactive frame. Record page-cache conditions. |
| Scroll frame p95 | ≤ 33 ms | Real Wayland, fixed viewport/scale and local fixture near 1 MiB. |
| Idle repaint and blocking UI work | None | Frame instrumentation and checks while HTTP/file/storage workers are busy. |

The limits are acceptance targets. Record milestone measurements with their
conditions and compare before and after changes meant to improve performance.

With a release build and an available desktop session, run
`python3 tools/benchmark.py` to measure fresh process startup and idle use.
The default run leaves the system page cache alone. The separate
`--cold-binary --idle-seconds 0` run asks Linux to evict the executable before
each launch. Shared-library and other system caches are uncontrolled.
Run `python3 tools/benchmark.py --scroll` on Wayland for a scripted exercise
of the response viewer with a local JSON fixture. It measures 120 intervals
after warm-up and samples PSS during the exercise.

## M0 GUI baseline

Ubuntu 24.04 x86_64, GNOME Shell 46.0 on Wayland, Ryzen 5 5600GT with
Radeon Vega graphics, Rust 1.100.0, Cargo's default release profile.
The prototype only renders a window with a URL field.

| Measurement | Result |
| --- | ---: |
| Unstripped binary | 19.56 MiB |
| Fresh process startup p95, 8 launches, uncontrolled page cache | 93.10 ms |
| Idle PSS | 45.23 MiB |
| Idle CPU over 30 seconds | 0.033% of one core |
| Size of a separately stripped copy | 14.05 MiB |

The full MVP needs a new measurement with all dependencies and fixtures.
Wayland startup was checked with `DISPLAY` unset. An isolated X11 display
verified a 2240×1520 physical window at scale 2 and a Unicode clipboard round
trip. The real desktop session reported an available Secret Service and
FileChooser v3. Functional Keyring and file chooser checks belong to later
milestones.

## M1 shell

On the same Wayland session, the unstripped shell was 19.77 MiB. Three fresh
processes measured 72.77 ms startup p95 with uncontrolled cache. In the
30-second idle interval it used 49.01 MiB PSS and 0.10% of one core. The visible
window redrew 26 times during the interval. An isolated X11 benchmark reported
zero UI frames and 0.00% CPU for an eight-second idle interval.

The X11 shell smoke check at scale 2 verified Unicode clipboard round trips,
Ctrl+T, Ctrl+Tab, and retaining both drafts after cancelling a dirty tab close.
The light and dark layouts were inspected down to the minimum viewport.

## M2 HTTP baseline

With the HTTP engine and default release profile, the binary was 27.61 MiB
(20.49 MiB for a separately stripped copy). A release that meets the size
target will need further size measurements after feature completion.

## M3 viewer baseline

On the same Wayland session, the scripted viewer rendered an 880,002-byte
JSON fixture. The p95 frame interval was 8.61 ms over 120 samples after
warm-up. Peak PSS sampled during the exercise was 71.02 MiB. This run
exercised the native viewer with a generated fixture, without a disk or
network payload in the benchmark path.

## M4 collections

On an isolated X11 profile, one keyboard Save reached a visible SQLite
commit in approximately 21 ms, including polling at 20 ms intervals. A
release test filtered a 1,000-request synthetic list in 42 µs. The filter
measurement covers the in-memory match and group pass.

## M8 release profile

The preview and the M8 binary were run on the same GNOME Wayland desktop
described above, with X11 disabled for these probes and with fresh profiles.
M8 uses `opt-level = "z"`, thin LTO, one codegen unit, and stripped symbols.
The native Wayland/X11 backends and certificate verification remain enabled.

| Measurement | Preview before M7 | M8 | Target |
| --- | ---: | ---: | ---: |
| Stripped executable | 26.14 MiB | 17.72 MiB | ≤ 20 MiB |
| Fresh process startup p95, 30 launches | 79.04 ms | 99.63 ms | ≤ 1 s |
| Startup p95 after attempted executable eviction, 30 launches | 96.54 ms | 114.08 ms | ≤ 1 s |
| Idle PSS | 60.68 MiB | 56.91 MiB | ≤ 80 MiB |
| Idle CPU over 30 seconds | 0.00% | 0.267% | ≤ 1% |
| Scroll p95, 120 intervals, 880,002-byte fixture | 8.61 ms | 8.74 ms | ≤ 33 ms |

The M8 scroll probe passed on rerun after one Wayland run timed out.
The Wayland idle sample recorded 82 UI frames. Repaint tracing during
development pointed to incoming input events. The quiet X11 probe sampled
zero UI frames and 0.00% CPU over 30 seconds.

A 24-request fixture used one tab and a 928,208-byte JSON response. On native
Wayland, with accessibility enabled on a private bus to drive the Send button,
settled PSS was 68.56 MiB for preview and 71.46 MiB for M8. On isolated X11,
settled PSS was 97.15 MiB for preview and 94.79 MiB for M8. Its M8 samples after
requests 6, 12, 18, and 24 were 94.77, 94.78, 94.78, and 94.79 MiB. Xvfb uses a
different rendering stack from the Wayland benchmark.
