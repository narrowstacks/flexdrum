# flexdrum-pool

One bounded worker pool for Flexdrum's CPU-heavy kernels: image bands, tiles, focus tiles, dust
candidates, Deflate strips. It sits below `fff-format` and `flexdrum-imaging`, so every crate
shares the same threads. Part of [Flexdrum](../../README.md). No dependencies.

| Function | What |
|---|---|
| `map(items, f)` | `f` of each item, results in the items' order. The caller works through the items too, helped by up to `threads() - 1` workers, so nested calls cannot deadlock. |
| `threads()` | How many threads one call may use; split work by this at most |
| `background(f)` | Runs `f` with its pool work queued behind everything else, on background-priority threads (scan finishing, focus measuring, tile prefetch) |
| `spawn(...)` | A named thread of its own beside the pool (a stream feeding a pipeline, an encoder), with its starter's priority |
| `configure(threads, all_background, set_background)` | Pool size, whether workers run at background priority, and the function that changes a thread's priority (the app passes its `platform::set_thread_background`) |

Results never depend on the pool's size: a pool of one runs everything on the caller and gives
the same answer.

```rust
let sums: Vec<u64> = flexdrum_pool::map(bands, |band| band.iter().map(|&v| v as u64).sum());
```

## License

MIT: see [LICENSE](LICENSE).
