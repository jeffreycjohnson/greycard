# §922. GPU work paced by one rule

A submission that runs too long loses the device on a weak integrated
card: the driver's watchdog resets it. The sharpen has kept each
submission near a quarter second since it was split, sizing the next
from the measured rate of the last. The lens blur and the three
effects (Bloom, Halation, Diffusion) each ran a whole frame in one
submission; on an integrated AMD card a 24 MP lens blur was one
submission of about four seconds.

**The rule, shared.** The sharpen's rule moved unchanged into
`greycard-gpu`'s `pace` module: fit the budget at the measured rate,
never more than twice the last timed submission, and probe with the
smallest piece when there is no rate. `Paced` applies it to
dispatches: each is cut into bands of workgroup rows, and bands fill a
submission up to the budget, with a rate kept for each kernel.

**No halos.** A band is the same dispatch with its first row added to
the invocation's row in the shader. Every kernel reads whole-frame
textures and none reads what another invocation of its own dispatch
writes, so a banded run is the whole one to the bit; a test holds each
op to that with bands of one row.

**What it costs.** Nothing once the rates are known: on an RTX 5070 Ti
a 24 MP lens blur takes 0.17 s paced or whole, and on the integrated
card four seconds either way, in submissions of a third of a second
at most. The first run in a session pays for its probes, about 0.3 s
on the fast card.

Local contrast, the dehaze, and the film still run whole.
