# Common offline capture session

`recording::capture` adds a shared, bounded software session around the
existing `recording::Take` storage, meter, dropout, cancel/stop and
non-overwriting WAV/AIFF save code. Capture-interface identity and provenance
are carried separately from the optional connected instrument and from the
POD signal-path selection used by existing take metadata.

## Admission and transport

`ValidatedPlan::native_podxt` reruns `Registry::plan` and then checks the
complete Linux PODxt Live contract: exact registry row/profile, normal capture
use, contract version, source declaration, two channels, packed S24_3LE and
the unreduced `78125/2` clock. An installed firmware version is not accepted
as proof. The resulting plan is still static source admission; session
initialization only creates the existing in-memory `Take`. No device or OS
audio API is opened. `G4_AUDIO_CAPTURE_LOCKED` and `AUDIO_STREAMS_APPROVED`
are both false, so the session opens no stream.

`ValidatedPlan::software_file` admits an explicit software source at one of
the recorder's supported integer WAV rates. The callback transport applies the
selected left/right channel map and queues whole stereo frames. The 64 KiB
payload queue stores audio and dropout events in one chronological sequence;
repeated overflow gaps coalesce only when adjacent. A bounded event-count cap
also bounds metadata overhead. One owner thread drains events into `Take`.
Generation numbers reject late callbacks. Terminal storage/drain errors freeze
input; stop still closes the take and keeps the failure cause. If accepted audio
cannot be committed to `Take`, it remains available as ordered pending audio or
dropout events for explicit recovery after stop. Cancel discards only in-memory
work and leaves prior saved files intact.

The recording `Panel` routes selected WAV-file and synthetic input through this
same `CaptureSession` and existing `Take` save path, while keeping the existing
unsaved-take and non-overwriting-save checks. Integer-clock synthetic input is
admitted as an explicitly generated S16 software source. The selected exact
PODxt rational clock has a separate software-synthetic S24 plan with no device
identity, declaration, or capture row; it does not initialize ALSA or claim
that the bytes came from a connected PODxt. Separately, the Panel can prepare
and revalidate
the source-supported Linux PODxt Live declaration from the selected Record Send
route, displaying its exact `78125/2` clock, S24_3LE format, channel map,
provenance contract, and take cap. This only inspects a static plan: it creates
no take and cannot start a stream. The external-interface check reports the
missing independently admitted identity/revision, route/map, format, rational
clock, OS backend, and provenance without fabricating an interface record.
Synthetic-input recording remains identified as synthetic and does not pretend
to be externally captured audio. This is offline in-app integration only; it
does not create or open an operating-system capture stream.

The sealed `recording::adapters::software::HostAudioBackend` supports only owned
synthetic S16LE PCM and caller-supplied canonical stereo WAV bytes. A
`PlannedStream` validates the source plan and chunk bound; `prepare` checks the
software identity, exact integer rate and channel count before a session can
start. Each bounded pull uses the existing queue, channel map, meter and take.
EOF and explicit stop finalize the take; cancellation discards it. A simulated
source error remains the terminal session error, and a wrong-thread call cannot
consume input. Rational/S24 and native plans are rejected by this software
boundary rather than rounded or promoted to hardware admission. This does not
open a file, enumerate devices, start a platform stream, or implement any OS
adapter ([#98](https://github.com/guirossibrum/VariaxWorkbench/issues/98)).

The session is a deterministic software contract, not a live real-time callback
or stream initializer. The inactive Linux ALSA translator now requires a
`ValidatedPlan` token created from the frozen registry; it revalidates source
identity, route kind, declaration, provenance, format, channel map, and exact
rational clock together with the supplied PCM negotiation tuple. A same-shaped
tuple cannot promote a software or unknown source to PODxt. This remains a
static source admission, not a report of physical runtime negotiation.

The adapter's pure `translate_read_result` boundary models the installed ALSA
`snd_pcm_readi` contract: a signed frame count, requested frame capacity, and a
borrowed interleaved buffer. It checks the buffer's byte extent from the admitted
two-channel three-byte sample format and only copies the returned frame prefix
into the bounded common queue. A zero-frame result remains a no-op only after
the common session validates owner, generation, and lifecycle; it adds no PCM
and changes no meter, clock, or queue state. The borrow ends before the callback
returns. A short read from a valid period can commit whole frames below the
minimum configured period size. The translator records `-EPIPE` as a terminal
discontinuity, `-ESTRPIPE` as a terminal suspension, and other negative results
as terminal adapter failures. ALSA read results give no exact lost-frame count.
The translator performs no FFI and retains no native buffer or PCM handle.

Native numeric values match the installed ALSA 1.2.16.1
`/usr/include/alsa/pcm.h`: `SND_PCM_ACCESS_RW_INTERLEAVED` is 3,
`SND_PCM_FORMAT_S24_3LE` is 32, `snd_pcm_sframes_t` is `long`,
`snd_pcm_readi` returns that signed frame type, and
`snd_pcm_hw_params_get_rate_numden` exposes the rational clock pair. The
`-EPIPE` and `-ESTRPIPE` results are translated using the local Linux errno
headers (`/usr/include/asm-generic/errno-base.h` defines `EPIPE=32`;
`/usr/include/asm-generic/errno.h` defines `ESTRPIPE=86`). The inspected ALSA
header SHA-256 is
`7b7bee209aca7a45b16c475bd950920b70b55734a6d80efedac1c98ed4a7e25e`. The
adapter rejects other access modes, formats, channel counts, clocks, impossible
frame counts, and buffers outside the bounded period size. Construction and
tests consume supplied values; they do not query ALSA or a device.

`SoftwareClockTracker` accepts explicit monotonic software timestamps and
cumulative frame positions. It computes expected elapsed nanoseconds using the
exact rational source rate, signed drift and parts-per-million, and cumulative
reported dropout frames with checked arithmetic. This measures only the
software observations supplied by an adapter. It does not measure device clock
drift, hardware timestamps, stream latency, or synchronization. Tests inject
observations and periods directly; they must not enumerate or open audio
devices. No resampling occurs and no fractional source clock is rounded.

## Inactive Linux ALSA stream lifecycle (#146)

The initial source is Variax 600 → PODxt Live Record Send 1–2 → stock
`snd-usb-pod`. The stream adapter takes an injected, configured but unstarted
PCM. The platform must supply independent evidence for that same attachment
and raw hardware PCM, the guitar and selected send, and channel order. A
display name, static plan, or matching sample tuple cannot establish the
route. The adapter admits the already-selected processed or clean instrument
send and uses the handle for capture.

On that same PCM the platform must report the current negotiated
RW_INTERLEAVED, packed S24_3LE, two-channel format, and exact `78125/2`
rate from the rational getter. The adapter also requires whole-frame period
and buffer geometry within the existing source-declared window, with the
buffer composed of the reported number of equal periods. Independently
observed nonzero input and output packet sizes must accompany the same route;
the buffer must be at least twice the larger packet size, with overflow rejected.
The dynamic minimum is an installed-module file observation, while the other
bounds come from pinned source. Runtime negotiation remains unverified. The adapter starts the
PCM only after all checks pass. The same owner
thread reads a bounded period and feeds the existing translator and common
session. Stop, cancel, disconnect and terminal read or storage failure
release the PCM once. The common take preserves accepted audio and any
pending recovery events. An overrun or suspend ends capture without
recovery, retries or a guessed lost-frame count. Cleanup errors are
retained separately from the reason capture stopped.

The optional Linux adapter connects this lifecycle to libasound 1.2.16.1's
PCM ABI. It takes ownership of a prepared PCM, checks the independently
supplied evidence against the same handle's raw capture address and state,
and queries its current hardware parameters. It reads at most one period per
call in nonblocking mode. Native calls are covered by injected fakes. The
public handoff requires a capture authorization with no issuer in the current
build. The application initializer stays disconnected.

The [#145 source contract](../hardware-gates/g4-contract.md) records the
installed module checks and the open, configure, prepare, start and cleanup
effects. The exact ALSA request and independent physical route observer
remain open. The owner procedure and approval for in-app live acceptance
stay in [#128](https://github.com/guirossibrum/VariaxWorkbench/issues/128).

### DAW route and in-app recording

A DAW can select an operating system capture input independently of
Workbench. The DAW path requires the OS or audio server to expose the
verified PODxt capture source. A DAW or server fixed to an integer project
rate such as 44.1 or 48 kHz cannot use the declared `78125/2` clock
unchanged. A route with conversion requires the server or DAW to open the
hardware successfully and convert from the source clock to its graph or
project clock. PipeWire documents resampling between device and graph
rates. Support for opening this PCM and preserving its channel order on
the installed ALSA node/profile remains unverified. The chosen server/DAW,
actual exposed source, and source and graph rates belong in a separate
DAW test procedure.
[PipeWire format and resampler properties](https://docs.pipewire.org/page_man_pipewire-props_7.html)

The planned Workbench capture workflow uses a direct hardware PCM and
requires exact native parameters throughout. Its existing file path rejects
integer WAV for the rational clock and supports an exact-clock AIFF with
sidecar for offline takes. The WAV wording in #128 needs reconciliation
with that requirement before any live acceptance procedure.

## Unsupported routes and remaining work

External identifiers always return `ExternalContractMissing`; a name, USB ID,
or registry accounting row cannot create capture support. The existing PODxt
`RecordRoute` remains signal-path metadata and is not reinterpreted as an
external-interface type. Registry-qualified direct PODxt and Variax 600 through
PODxt plans can be validated offline; the Linux ALSA adapter consumes that
static declaration but does not open a native route. It does not establish a
physical capture backend or actual negotiation results.

Platform blockers are tied to concrete source and bounded local environment
checks. The local search covered `/usr/include`, `/usr/local/include`, `/opt`,
and the existing Cargo registry source cache; it found no Windows SDK
`audioclient.h`/`mmdeviceapi.h` or macOS Core Audio `AudioHardware.h`,
`AudioUnit.h`, or AudioQueue headers. Those missing headers do not block the
inactive WASAPI and direct-USB plans below: a fake-tested adapter does not
compile against them. An earlier contributor-shell search also
found no `cargo`, `rustc`, or `rustup` on its default `PATH`; that is historical
environment evidence. The currently provisioned shared pinned toolchain is
Cargo 1.99.1, rustc 1.99.1, and rustfmt 1.10.0-stable. This toolchain does not
provide Windows or macOS SDK headers in this Linux worktree. The configured
`.github/workflows/offline-core.yml` matrix runs portable-core/file checks on
Ubuntu 24.04, Windows 2025, and macOS 15, with no native audio-adapter target
or SDK contract step. Those jobs are not native-adapter compile proof.

Platform blockers:

| Platform | Available source paths and facts | Exact missing contract and effect |
| --- | --- | --- |
| Windows | The saved descriptor is vendor-specific, so the in-box USB Audio class drivers do not publish it. The x64 INF includes `wdmaudio.inf` and registers audio, render and capture categories. `recording::adapters::offline_asio` is a software contract test, not an ASIO ABI, a device emulator, or a Windows backend. See [#625](#podxt-live-on-macos-and-windows-625). | `adapters::windows_wasapi` models fake runtime mix-format mapping/refusal, buffers, flags, stop and loss. Silent packets write the declared frame count as zeros; timestamp errors retain samples and mark timing uncertain. A discontinuity on the first buffer is ignored; later discontinuities terminate capture. Float formats are explicitly refused. It has no Windows API or live stream path. The INF registration is not proof this topology has a bridge pin; actual endpoint and mix format remain unknown. ASIO remains optional. |
| macOS | The same vendor-specific interfaces are not an Apple USB Audio class device. The 7.6.8 kext is Intel-only and is not the direct route. The pinned libusb 1.0.27 Darwin backend submits isochronous transfers. See [#625](#podxt-live-on-macos-and-windows-625). | `adapters::macos_usb` models an inactive direct-USB contract with fakes: interface 0, alternate 1, endpoint `0x82`, bounded caller-owned buffers, eight per-transfer packet results, variable and zero-length packets, endpoint-wide cancellation, completion-gated release, submission refusal, and the Linux-declared six-byte tuple. It has no native transport or device path. A real capture must confirm the physical frame, channel order, valid bits, packet timing and disconnect behavior. The eight-byte kext stride does not apply. |

### PODxt Live on macOS and Windows (#625)

Offline only. No device was opened. The pinned inputs are the saved
`0e41:4650` descriptor in [PODxt Live direct USB](podxt-usb-direct.md), the
Linux `78125/2` and six-byte `S24_3LE` declaration in
[PODxt Live USB audio](pod-usb-audio.md), the Intel 7.6.8 kext study in
[the macOS driver note](../research/driver-macos-podxt.md), and the x64 driver
study in [the Windows driver note](../research/driver-windows-podxt.md).
Public class-driver scope is Apple's
[TN3190](https://developer.apple.com/documentation/technotes/tn3190-usb-audio-device-design-considerations)
and Microsoft's
[usbaudio.sys](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/usb-audio-class-system-driver--usbaudio-sys-)
and
[usbaudio2.sys](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/usb-2-0-audio-drivers)
pages. Those drivers publish a capture device when the hardware enumerates as
USB Audio class. This descriptor's interfaces are vendor-specific.

**macOS route.** TN3190 requires a USB Audio Class device before Apple's
built-in driver publishes a Core Audio device. This PODxt Live does not
qualify, so the operating system does not expose it without a vendor driver.
The 7.6.8 package's audio kext is x86_64 only, matches interface 0, and has
no Apple silicon image. The app does not depend on that driver. The remaining
route is direct isochronous USB on interface 0 alternate 1: input `0x82`
(252-byte packet limit) and output `0x01` (240-byte packet limit). Linux
`snd-usb-pod` already uses that pair. It is not an admitted capture plan.

**macOS clock.** The Linux declaration is the rational knot `78125/2`. It
rejects 44100 and 48000 as that PCM rate. The Mac kext advertises 44100,
48000, 88200 and 96000 Hz as host format records with a zero fraction. The
driver note treats those integers and the Linux knot as different layers, so
the advertised rates are not the bus clock. Core Audio has no sample-rate
property to read, because the class driver does not publish the device. A
direct adapter would have to carry `78125/2` as a source declaration.
Negotiation on a Mac is not shown.

**macOS layout.** Linux and the kext's pipe-side preparation both describe
two channels and a six-byte frame, which fits two packed 24-bit samples. The
kext's host-side copy then steps eight bytes per stereo frame. That stride is
the internal callback buffer. It does not say which channel is first, which
bytes are valid, or how they align. Do not call it packed 24-bit or 24-bit
inside a 32-bit word. The USB packet's own sample bytes are still the
six-byte inference, not a capture.

**macOS lifetime.** The kext clears its own engine buffers on start. Those
buffers belong to the kext, and that path is not the direct route. libusb's
asynchronous API takes a caller-supplied buffer, submits it with
`libusb_submit_transfer`, and invokes the user callback from the
event-handling context. `libusb_cancel_transfer` is asynchronous. On macOS,
cancelling one transfer on an endpoint cancels every transfer on that
endpoint
([asynchronous I/O](https://libusb.sourceforge.io/api-1.0/group__libusb__asyncio.html)).
The pinned copy is libusb 1.0.27 in `libusb1-sys` 0.7.0. Its Darwin backend
`darwin_submit_transfer` sends `LIBUSB_TRANSFER_TYPE_ISOCHRONOUS` to
`submit_iso_transfer`. Cancel of that type calls `darwin_abort_transfers`,
which calls `AbortPipe`; `kIOReturnAborted` becomes
`LIBUSB_TRANSFER_CANCELLED`. `darwin_async_io_callback` stores the kernel
status and signals completion. `darwin_handle_transfer_completion` copies
each packet's status and actual length. If the cached device is already gone,
cancel returns `LIBUSB_ERROR_NO_DEVICE`. rusb 0.9.4 only classifies an
isochronous endpoint. It does not submit one. A live adapter would submit
through this libusb path.

**macOS recommendation.** Write an inactive direct-USB adapter and test it
with fakes. It can name interface 0 alternate 1, input `0x82`, the declared
rate `78125/2`, and two-channel packed 24-bit little-endian frames of six
bytes. Each bounded fake transfer carries a packet array with independent
status and actual length per packet. Empty successful packets add no frames;
short/full packets are copied separately so buffer gaps cannot become PCM.
Submission refusal stops new work, endpoint-wide cancellation waits for all
accepted submissions to complete, and each submitted buffer is released once.
The fake producer emits that declared layout. The adapter does not
open a device. The eight-byte kext stride is outside this route, so it does
not block it. A real capture is what confirms that this POD emits that frame,
channel order and valid-bit placement, and how this hardware disconnects.
The Linux declaration is not that measurement. The checkout's
`MACOS_ADAPTER_BLOCKER` string names the missing native transport and the
remaining physical capture evidence.

**Windows route.** The same vendor-specific interfaces do not match
`usbaudio.sys` or `usbaudio2.sys`, which load for USB Audio class devices.
WASAPI therefore has no in-box class-driver endpoint for this POD. A WDM
driver that registers the audio category is a separate path, described with
the clock below. The pinned x64 package registers Wave capture and render
under the friendly name `Line 6 PODxt Live`, and a user-mode server named
`ASIO PODxt Live` that opens a device interface and sends a kernel-streaming
property request. That path needs the vendor driver. The package has no
ARM64 driver image. The driver claims both USB interfaces during startup, so
a direct claim contends with it.

**Windows clock, layout and lifetime.** The Windows note does not record an
ASIO sample rate, sample type, or the bytes in each ASIO channel buffer.
`timeGetTime` is a host timer. The Linux knot and the Mac integer list are
not Windows measurements. That missing ASIO layout does not block WASAPI.
[Audio Endpoint Builder](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/audio-endpoint-builder-algorithm)
watches `KSCATEGORY_AUDIO`. When a driver registers that class, the builder
creates an endpoint for each unconnected bridge pin that has a PCM, AC3 or
WMV path to a host pin. WASAPI clients open that endpoint and call
`IAudioClient::GetMixFormat` before `Initialize`; shared mode accepts that
format
([device formats](https://learn.microsoft.com/en-us/windows/win32/coreaudio/device-formats)).
The x64 INF includes `wdmaudio.inf` and registers audio, render and capture
categories. The study does not quote the category GUID or a bridge pin, so
this is evidence that an endpoint can appear with the vendor driver installed,
not a measurement that this topology has a pin the builder accepts.
`recording::adapters::offline_asio` is a software contract test. It is not an
ASIO ABI, a device emulator, or a Windows backend. The portable-core CI jobs
do not compile a native adapter.

**Windows recommendation.** With the vendor driver installed, Windows may
offer the POD as a WASAPI capture endpoint. The fake-only
`windows_wasapi` module maps an injected runtime mix format instead of baking
in `78125/2` or the six-byte USB frame. It accepts the shared session's
supported stereo PCM16 rates and gives explicit refusal reasons for other
rates, channel layouts and sample formats. A Windows endpoint may report
floating point; this adapter refuses that format in this phase. Silent
buffers write zero PCM for their reported frame count. Timestamp errors keep
the packet samples and mark timing uncertain without claiming sample loss. A
discontinuity on the first buffer is ignored because no prior audio is missing;
later discontinuities terminate the take. Combined silence/timestamp and
silence/discontinuity flags are covered with fakes. The adapter has no Windows
API path. A real machine is still required to confirm endpoint enumeration and
the actual mix format. ASIO remains optional; its buffer layout is unknown.
The `WINDOWS_ADAPTER_BLOCKER` string records the missing native adapter and
actual endpoint evidence.

The task forbids acquiring new SDKs or source files, so the OS contracts cannot
be filled by guessing API structures or by using another product's defaults.
The independently admitted external-interface record is missing entirely. In
`research/audio-inventory-schema2.tsv` the inventory schema has only `name` and
`role`; `src/rig/audio.rs` exports one static PODxt Live Linux declaration;
`docs/research/audio-capability-registry.md` leaves other rows unresolved or denied. No
admitted row binds a canonical interface identity and revision to the input
channel map, sample format, rational source clock, OS backend, and evidence
provenance. Those are the missing fields and source relation needed before an
external plan can pass admission. The PODxt declaration is not an external
interface or a runtime-negotiated result. No physical capture or hardware
clock timing is inferred. There is no global audio setting, privileged path,
monitor/re-amp activation, or hardware override.

### Acceptance-criterion status matrix

This finite matrix ties the six audio-integration criteria to the current
implementation and exact remaining dependencies. A documented platform blocker
counts for criterion 2; it does not imply an adapter or live capability.

| Criterion | Current implementation or evidence | Status and remaining dependency |
| --- | --- | --- |
| 1. Integrate recorder behavior with the common capture API | `ValidatedPlan` and `CaptureSession` own software-file and synthetic Panel sessions; `Take` remains the shared storage/save implementation. The Panel's simulated-callback choice writes generated interleaved S16 into Rust-owned fake halves, submits explicit software notifications to the same `CaptureSession`, and drains into the same `Take`; there is no second queue or Take. An atomic backpressure rejection retains the Panel cursor and permits retrying the same frames; tests verify accepted data and saved WAV chronology. Workflow tests cover both integer clocks, cancellation/restart, exact PCM/WAV payloads, save collision/failure/success, and re-open parsing. | Partial. This adds a portable software workflow only; complete platform/source-planning operations remain outstanding. |
| 2. Establish each platform adapter contract or record a bounded blocker | Linux has an inactive prepared-handle libasound adapter and fake native-boundary tests. Windows has `windows_wasapi` fake runtime-format and lifecycle tests plus the version-pinned driver trace; `offline_asio` remains a separate software model. macOS has the fake-only `macos_usb` contract, plus the vendor-specific route finding and libusb 1.0.27 Darwin isochronous submit, cancel and completion evidence. | Partial. Linux still needs a reviewed acquisition procedure, exact negotiation and physical route evidence. Windows still needs native adapter review and real endpoint/mix-format evidence; ASIO remains optional. macOS still needs native transport review and a real isochronous capture to confirm the device frame. CI does not compile native adapters. No acquisition or live probe is authorized. |
| 3. Admit source records and negotiated format/clock provenance | The frozen registry admits one static Linux PODxt Live declaration. External records remain absent; Windows and macOS facts do not provide an admitted plan or runtime negotiation. | Partial. Requires independently sourced identity/revision, channel map, format, rational clock, backend, and provenance for each additional source. |
| 4. Preserve bounded queue, chronology, error, recovery, and lifecycle behavior | `CaptureSession` uses bounded chronological audio/dropout events, owner-thread drain, generation checks, terminal errors, recovery events, and stop/cancel ownership. The offline ASIO-style model interleaves borrowed source-order channel buffers, applies the channel map once in `CaptureSession`, and atomically stages only the bounded clock tracker and current chunk. Adapter lifecycle/delivery operations are bound to the exact external session identity and original owner; matching-plan replacement sessions are rejected before state changes. Tests cover bounded staging independent of Take length, malformed foreign-thread notifications, same-thread alternate sessions, fresh foreign-thread sessions, repeated lifecycle, cancel/disconnect/dispose, fresh generations, and late callbacks. | Partial. The offline software tests do not verify native callback ownership, physical stream recovery, or device timing. |
| 5. Use common controls for admitted native/external plans | Panel offers route, clock, input, and shared start/feed/stop/cancel/save controls; its Linux PODxt test option revalidates the static declaration and routes generated S24 PCM through the ALSA read-result translator and common session. The source-neutral simulated-callback choice is available for 44.1/48 kHz software clocks and uses the common Panel session, Take, and save path. External-plan checks report missing admission fields. | Partial. Both generated-data paths verify offline planning/adapter translation and common Panel lifecycle, but neither negotiates or captures a native stream. An external plan still requires an independently admitted interface record; it cannot be inferred from PODxt, WAV, or synthetic metadata. |
| 6. Validate portability and dependency provenance | Offline portable-core/file workflow covers Linux, Windows, and macOS; it does not compile native audio adapters or supply platform SDK contracts. ALSA declarations are tied to the installed header version and digest. | Partial. Requires platform-specific adapter builds/contracts and exact-head checks when code changes; current configured workflow is not adapter validation. |

Validation is limited to deterministic injected buffers, software file input,
the frozen static registry, and the configured exact-head command-v1 checks.
Tests must not enumerate or open audio devices. Test results apply only to the
exact head named in the README/project receipt; they do not establish platform
adapter behavior, physical capture, drift, or safety.
