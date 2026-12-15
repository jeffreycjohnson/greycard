# §896. The GPU AMaZE, the same twice

The GPU AMaZE did not give the same bits twice on one driver. On
integrated AMD graphics under Mesa's RADV, two runs of one build
agreed on 1052 of 1692 outputs (the tests' inputs, odd sizes, all
four Bayer layouts, tile edges, and the dual), and three of the
AMaZE tests failed there, the seam between batches among them. An
NVIDIA card and the software device repeated to the bit all along.
The roadmap's line named the NVIDIA card; the run it came from was
on the integrated graphics.

**The cause.** Two passes walk a tile row by row, 160 threads to a
row, and each thread read the weights its neighbors had just
rewritten in the row above: the horizontal and vertical weight where
green is interpolated at a chroma site, and the diagonal weight
after it. Those reads went through the storage planes behind
`storageBarrier`. WGSL orders such accesses. The SPIR-V naga writes
for them is the GLSL450 memory model, with no `Coherent` on the
buffers, and that model does not promise one invocation another's
write to a buffer, barrier or not. We take that for why RADV showed
old values at some columns; we have not looked inside the driver.
No other pass of the AMaZE, the X-Trans demosaic, RCD, VNG4, or the
dual reads a cell another thread of the same dispatch writes; each
was walked.

We ruled out one other reading: that the dispatches of one compute
pass may run out of order. WebGPU makes each dispatch its own usage
scope and wgpu puts a barrier before each, so splitting a pass by
kernel would change nothing.

**The fix.** The two passes hand rows between threads in workgroup
memory, a ring of four rows behind `workgroupBarrier`, which both
WGSL and SPIR-V guarantee. In the storage planes a thread now
touches its own column alone. One barrier a row as before, the same
16 dispatches a batch, and no measurable change in time.

**Checked.** The output is bit-identical to the old shader's on the
software device, so no tolerance moved. On RADV every one of the
1692 outputs now repeats and the AMaZE tests pass; on the NVIDIA
card the GPU tests pass as before. The two vendors still differ
from each other in the last bits, within the tests' tolerance of
the CPU reference, as any two float implementations may. A new test
runs the AMaZE eight times over five scenes and two layouts across
several tile columns and asks for the same bits; it fails on RADV
without the fix.
