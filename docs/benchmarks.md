# Memory benchmark methodology

Run the host-side workloads from the repository root.

```powershell
New-Item -ItemType Directory -Force build | Out-Null
cargo run -p zi-benchmarks --release --locked > build/memory-benchmarks.csv
```

The CSV reports elapsed nanoseconds, the peak increase in requested live heap
bytes and the size of the explicit input and scratch storage for each
workload. It covers physical-frame allocation, ELF validation, ZIP
creation and extraction, browser page parsing and HTTP body decoding.
The frame workload also reports its peak physical page count on stderr.

The benchmark runs one thread in a release build. A tracking wrapper around
the host allocator counts requested allocation sizes and resets the peak
before each workload. Explicit workspace sizes describe the named buffers and
state, including stack-backed buffers. They exclude compiler-generated stack
frames and allocator overhead. Each workload repeats a fixed input and uses
an optimization barrier around the measured operations.

These results describe the host implementations and fixed inputs. They
exclude kernel page tables, guest memory, device buffers and scheduler
overhead. Timings depend on the host, toolchain and background load. Record
those details and repeat the run when comparing revisions. Guest-wide memory
regression thresholds remain open.
