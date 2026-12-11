# §852. The lens an export names from its own lens specification

Issue 447: a Sony ZV-1 export showed "No lens information" in iOS
Photos. The camera writes no `LensModel` (`0xA434`), which is the one
tag Photos reads for a lens, but its raw does carry the lens
specification (`LensSpecification`, `0xA432`): the shortest and
longest focal lengths and the largest apertures at each, 9.4 to 25.7
mm and f/1.8 to f/2.8 for the ZV-1. An export copied the specification
and so left the lens unnamed.

Where the source names no lens, the export now writes one from the
specification, as `LensModel`, in the form exiftool prints `LensInfo`:
"9.4-25.7mm f/1.8-2.8" for a zoom, "18.3mm f/2.8" when both ends are
the same. The numbers are the file's own, so the name cannot be the
wrong lens, and no table of cameras has to be kept.

- A name the file states always stands, and so does one named before
  ([`name_lens`]: the lens found for the file or picked by hand). The
  specification is read last.
- A specification with any of its four values zero or unknown (0/0),
  as an adapted manual lens tends to write, names nothing.
- `LensMake` is left as it is: a specification says nothing of who
  made the lens.

The first attempt named a compact's lens from lensfun's entry for its
body. That is the database's label, not a lens ("X100V & compatibles",
"DSC-RX100 VI & compatibles"), and it is taken back out.
