# §904. Shaders kept to what FXC compiles

Issue 600: on a Windows 11 machine with old Intel graphics the editor
quit at start. Its log showed the display shader failing to compile on
Direct3D 12.

## The cause

wgpu compiles our WGSL to HLSL and hands it to DXC, the compiler in
`dxcompiler.dll`, which we ship beside the editor. Where that library
does not load, wgpu falls back to FXC, the older compiler that comes
with Windows. FXC refuses a write to one component of a vector or one
element of an array through an index it cannot count at compile time
("array reference cannot be used as an l-value; not natively
addressable"), and it gives up on loops it cannot unroll. Four of our
shaders had such writes: the viewport's gamut walk and its look bands,
the X-Trans fill, RCD, and VNG4. Every release since 0.13.0 had them.

## The fix

Each such write is gone. A vector is built whole with `select`, the
gamut reach is written out without its loop, the look's band arrays
are filled as locals and stored whole, and X-Trans's `[3][6]` table is
one flat array of 18. The pictures are the same bits: the GPU suites
pass unchanged on lavapipe, an NVIDIA card, and an AMD one.

## The guard

FXC does not run on Linux, so a test stands in for it. `greycard-gpu`'s
`fxc` module (behind the `testing` feature) parses a shader with naga
and walks its statements for a store through an access whose index is
not a constant; a component write is allowed only inside a loop naga
can count. `no_shader_writes_where_fxc_cannot` runs it over every
shader file in `greycard-gpu` and `greycard-viewport`, and fails if a
file in either folder is not on its list, so a new shader cannot skip
it.

## What is not done

We have not run FXC itself: the check encodes the two refusals we know
of, and the reporter's machine is the test of the rest. The guard
accepts a component write whose index is not its loop's own counter.
A display shader that still fails to compile ends the run in a panic,
not a message. The Windows on ARM package ships no `dxcompiler.dll`,
so it always takes FXC.
