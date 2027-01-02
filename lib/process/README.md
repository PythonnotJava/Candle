# Process

`import process;` provides typed snapshots and process controls. Existing callers
of `Process.run`, `Process.exec`, timeouts, environment overrides and `CancelToken`
can continue using them without an import.

```candle
import process;

int main() {
    if (!Process.supported()) { return 0; }
    ProcessSnapshot snapshot = Process.snapshot();
    if (snapshot.error != 0) { print(snapshot.error); return 1; }
    for (int i = 0; i < snapshot.rows.length; i++) {
        ProcessInfo row = snapshot.rows[i];
        print(row.name);
        print(row.pid);
        print(row.memoryUsage);
    }
    ProcessInfo? me = Process.find(Process.id());
    if (me != null) {
        print(me!.executable);
        print(snapshot.childrenOf(me!).length);
    }
    return 0;
}
```

## Reading counters

- `Process.snapshot()` takes one synchronous observation. Reuse its `find(pid)`,
  `parentOf(row)` and `childrenOf(row)` methods to traverse the same observation
  without another system query. `Process.list()` is a shortcut for its rows.
- `Process.find(pid)` returns one row or null. It collects the executable path,
  account and command line by default. Pass `details: false` to skip these
  queries. Full enumeration skips them unless `details: true` is requested.
  Command lines can contain secrets. Keep them out of logs and telemetry.
- `row.parent()` and `row.children()` take fresh observations. PID reuse is
  checked using the native creation key. `row.sameInstance(other)` compares
  the PID and creation key. `startedMillis` uses Unix time.
- `cpuUsage` reports the percentage of machine capacity, using elapsed time,
  logical CPU count and the delta of `userMicros + kernelMicros`.
  `readBytesPerSecond` and `writeBytesPerSecond` measure process I/O transfer
  rates. They include non-disk transfers. Poll on one thread at a steady
  interval, such as once per second. Full snapshots and individual lookups
  have separate thread-local baselines.
- The first rate, a reset counter, and unavailable counters report `-1`.
  Unavailable text is empty. A zero `creationKey` means the identity could
  not be checked. A zero `affinityMask` means the mask is unavailable.
- `memoryUsage` and `peakMemory` are resident bytes including shared pages.
  Windows `privateBytes` measures private committed memory. The resident
  working set and private commit measure different things.

## Monitoring from a UI

Create a `ProcessMonitor` once per view. Its worker starts sampling immediately
and keeps one unread lightweight snapshot. A delayed consumer gets the latest
snapshot, with no backlog. Each monitor owns a separate rate baseline.

```candle
import process;

Future<int> main() async {
    if (!Process.supported()) { return 0; }
    ProcessMonitor monitor = ProcessMonitor(intervalMs: 1000);
    try {
        for (int i = 0; i < 30; i++) {
            ProcessSnapshot? update = await monitor.pollAsync(rowsPerSlice: 64);
            if (update != null) { print(update!.rows.length); }
            await Future.delayed(Duration(milliseconds: 100));
        }
    } final {
        monitor.close();
    }
    return 0;
}
```

`poll()` returns immediately if no update is ready and otherwise decodes the
entire observation on the caller. `pollAsync()` parses the JSON once and yields
between batches of 1 to 65536 rows. It does not preempt the initial parse or a
single batch. Poll from one event loop. An overlapping poll returns null.
`close()` cancels a pending result, waits for any in-flight OS query to finish
and releases the worker. The interval range is 50 to 3600000 milliseconds.

## Managing a process

Use an explicitly selected `ProcessInfo` and check the returned boolean.
`isAlive()` reopens and verifies the original process. `terminate(exitCode: 1)`
requests forced termination and can return before the OS has finished.
`suspend()` and `resume()` request a pause and its matching release. Pausing
an application that holds locks may stall its dependents. Only act on
processes you own and intend to control.

Windows additionally accepts `setPriority(ProcessPriority.belowNormal)` and
`setAffinity(mask)` with a nonempty processor-group mask. Real-time priority
is excluded. Fetch a fresh row to see updated values.

| Status | Meaning |
| --- | --- |
| `0` | Successful operation |
| `ProcessError.unsupported` (-1) | Unsupported target or operation |
| `ProcessError.stale` (-2) | Missing or changed process identity |
| `ProcessError.protectedTarget` (-3) | Protected target, including the current process |
| `ProcessError.invalid` (-4) | Invalid arguments or response |
| Positive value | Windows error, unsigned NT status or Linux errno |

`snapshot.error` describes enumeration failure. `row.queryError` describes
failures opening the process or reading its identity. `row.lastError` belongs
to its latest liveness check or management request. Missing per-field data
can also result from an access restriction. No operation elevates privileges.

## Platforms

- Windows uses a Tool Help snapshot and limited-access process handles.
  The command line and process-wide suspension depend on optional NT APIs.
  Control checks the creation key and the critical-process flag on the same
  handle used to perform the operation.
- Linux uses procfs. Detailed reads count descriptors and join argv with
  spaces, capped at 128 KiB. Control requires pidfds. Termination uses SIGKILL
  and ignores the Windows exit code. Setting priority and affinity is
  unavailable on this backend. Linux runtime validation is pending.
- Browser, standalone Wasm and other unsupported hosts return
  `Process.supported() == false`, PID `-1`, an empty list, null lookups and a
  snapshot error of `ProcessError.unsupported`.

## Verification

Run `candle run lib/process/tests/snapshot.candle` and
`candle run lib/process/tests/monitor.candle` from the SDK root.
The Rust tests in `crates/candle-stdlib/src/system_process/tests.rs` exercise
management operations exclusively on a dedicated child process.
