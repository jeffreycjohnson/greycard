# §889. sccache's server kept through a long compile

Issue 359, after §866.

On 2026-12-12, the day sccache went in, two of the four Mac legs
looked at logged "The server looks like it shut down unexpectedly,
compiling locally instead". Their test builds took 44 and 46 minutes,
where the two that kept their server took 29 and 31.

## The cause

sccache runs each compile in a background server, which quits after
600 seconds without a request. Only a new request restarts that clock
(`ShutdownOrInactive` in sccache 0.21.0's `src/server.rs`); a compile
still running does not. On quitting it gives running compiles 10
seconds, then drops them, and the client starts them again without it.

When greycard-slint has to be compiled, the rest of the build runs
out of work while it waits. The build's timing reports give the last
compile started before each failure, and both servers died 610 seconds
after it:

| run | last compile asked for | server lost |
|---|---|---|
| [48939704595](https://github.com/jessolmstead/greycard/actions/runs/48939704595) | 1077 s | 1687 s |
| [48947624035](https://github.com/jessolmstead/greycard/actions/runs/48947624035) | 972 s | 1581 s |

The longest such wait in the legs that did not fail was 563 and 569 s
on the Mac, 577 s on Windows and 268 s on Linux, so Windows was close
to it too.

## The fix

`SCCACHE_IDLE_TIMEOUT` is 0 on the two steps that use sccache, which
turns the idle shutdown off. The runner is thrown away after the job,
so nothing needs the server to stop by itself.

## The Mac, measured

§866 had no number for the Mac. On the fork, with every library but
two fetched, its test build took
[12.4 minutes](https://github.com/ophilli/greycard/actions/runs/48943290103),
against [22.1](https://github.com/jessolmstead/greycard/actions/runs/48610849701)
for the same job without sccache. That needs greycard-slint unchanged:
a pull request that edits it compiles it again, and saves little.
