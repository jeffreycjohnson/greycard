# §851. A card out of memory steps down

A card with no room for a full-size texture used to end the develop
with "the worker panicked: wgpu error: Out of Memory" on the status
line (issue 195). The device was not lost, so none of what a lost
device does ran.

## Where it came from

Every op on the card makes its textures inside an error scope, and an
out-of-memory there already came back as an error. Two full-size
textures were made outside any scope: the picture the viewport's walk
ends in, and the sharpen's delta plane. Their error went to the
window's handler for errors nobody caught, which panics on what it does
not know, on the worker's thread.

Apart from that, an out-of-memory a scope did catch counted as any
device error, and the viewport's walk let the card go for the session.

## What happens now

- Both textures are made in a scope, and a scope reports an
  out-of-memory apart from other errors (`Error::OutOfMemory`).
- On the first one in a walk, the walk drops what it keeps on the
  device, the ops let their kept working sets go, and the walk runs once
  more.
- On the second, that stage runs on the processor, with the card kept.
  The picture is the reference's, bit for bit; it is only slower.
- The size is remembered (`memory.rs`): a picture at least as large, by
  its count of pixels, is declined for 30 s without asking the card,
  doubling to 5 min while the shortage keeps coming back, and forgotten
  after a quiet spell. A smaller picture uses the card all the while.

A shortage is the card's state now, not the machine's: another program
may let memory go a minute later, so we neither retry every frame nor
give the card up.

Nothing is said on screen. The log has one line for the retry and one
for the step down, with the size and how long that size is held back.

## The viewport's own upload

The viewport's uploads, on the window's thread, ran outside any scope
too, so a card with no room for the developed picture ended the
process. The picture, its stand-in, the masks' planes, and the range
masks' picture are now made under validation and out-of-memory scopes,
and only what was made is written. Short of room, the picture goes up
reduced, by twice the factor at a time down to a 1024-pixel long side,
the planes alike, on the upload and on the take back after a loan.
Past that nothing is shown, and the picture before comes down too,
since the window's geometry is the new frame's. While the shortage
holds, on the engine's back-off, a picture as large goes up no larger
than the last that fit; whole after.

## What is left

- A reduced picture in the viewport is not said on screen; the
  wording is undecided, and the log has the size.
- The learned models' memory is not let go before the retry: ONNX
  Runtime's one WebGPU context gives nothing back while any model's
  session is held.

## Tests

A seam fails an allocation from a count of pixels up, inside the op's
scope. The engine's tests hold a develop under it to the reference's
picture after exactly two tries at the card, no new try at the same
size, the card used again at half the size, and nothing reaching the
uncaught handler. A second seam asks the sharpen's delta for a side
past the device's limit, a real error from the card, on each of the
four ways to it.
