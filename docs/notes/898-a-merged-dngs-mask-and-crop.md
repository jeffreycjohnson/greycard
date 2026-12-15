# §898. A merged DNG's mask and crop

A panorama merged in Lightroom opened with smeared bands along its
edges (issue 589). The stitched picture does not fill the DNG's
rectangle. The writer fills the rest by repeating edge pixels, says
which pixels are real in a transparency mask (a SubIFD with
NewSubFileType 4 and PhotometricInterpretation 4, with reduced
copies), and stores the crop it shows the frame through in the
file's XMP packet (`crs:HasCrop`, `crs:AlreadyApplied`, and the four
`crs:Crop*` shares). We read neither and showed the filler.

**A default frame, not an edit.** A camera's in-camera aspect is
already a default crop that depends on the file (`raw::CameraFrame`):
an edit with no crop of its own is framed to it, a crop of the
user's overrides it, and the index, thumbnails, decode, and export
follow it. A masked DNG now feeds that same frame. Nothing is
written on open, the Crop tool can widen to the whole rectangle,
and no pixel is cut from the data.

**Which frame.** The packet's crop, when the packet says there is
one and it is not already applied: the same parser the Lightroom
import uses, moved into the core, its shares taken of the decoder's
area in the file's own way up and rounded inward. Otherwise the
largest upright rectangle wholly inside the mask, read from the
largest copy of at most 8.4 MP; on a reduced copy every side comes
in by one of its pixels, since we do not know how the writer
reduced it. A copy opaque everywhere gives no frame. A turned crop
falls to the mask, as the camera frame has no angle. On the report's
frame the packet's crop is used and no mask pixel is read.

**Our own reader.** rawler decodes the full-size mask at every
decode, but its reader is private and reads only the full size, and
its public route sizes its work by the file's own tile and stream
sizes. A head read at every index pass cannot afford either, so the
core reads the mask itself: strips or tiles, 8 or 16 bits,
uncompressed, Deflate with the predictors, or JPEG XL.

**Every byte is hostile.** The first version aborted the process on
a 131 KB file whose tiles were a million rows tall, and spent 19 s
on an 18 KB file whose tiles all pointed at one small stream; an
independent review built both. A chunk may not overhang its mask
beyond 16 pixels, chunks may not share or overlap bytes or be
empty, the decoded samples are charged against twice the mask's
pixels, and a mask over 8.4 MP or 64 MB of chunks gives no frame.
Only one mask of a file is ever decoded. The worst small file we
could build now costs 0.25 s with Deflate and under a second with
JPEG XL, in a debug build. Anything damaged gives no frame and
never fails the open. A fuzz target reaches the new reads.

**No lens profile by itself.** A merged frame is not its lens's
geometry, so the automatic pick chooses nothing for a DNG with a
mask or whose packet says `aux:IsMergedPanorama`; a profile picked
by hand still applies. The lens panel reports it as a lens with no
profile, the state it had, since saying more needs new words.

**The library.** Schema 32 marks every DNG row's tags unread, so a
library reads each DNG's head once more and finds its frame.
