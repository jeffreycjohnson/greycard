# §895. A sidecar's position in the export

Issue 574: a frame geotagged after the shoot, by a tool that writes the
position into the XMP beside the raw, exported with no position. An
export's GPS tags came from the original file's EXIF alone, and our XMP
reader took no GPS field.

**What is read.** `exif:GPSLatitude` and `exif:GPSLongitude`, in either
of the XMP specification's forms (degrees, minutes, and seconds, or
degrees and decimal minutes, with the hemisphere's letter), and
`exif:GPSAltitude` with its reference, as attributes or elements of a
top-level description, the namespace matched by its URI. A sidecar is
untrusted text: a coordinate out of range, over 64 bytes, or half of a
pair is no position and costs the frame nothing else. A raw also takes
the position of the short-name XMP it shares with its own JPEG, the way
it takes a rating from it.

**Whose word stands.** The sidecar's, as with a rating: it is the later
and deliberate one. It replaces the camera's whole GPS directory, since
the camera's time, heading, and accuracy belonged to its own fix. But
some editors copy the camera's position into the XMP unasked, and that
must not cost an export the camera's GPS time and heading: a sidecar
position within a millionth of a degree of the camera's leaves the
camera's directory as it is.

**Where it goes.** Into the EXIF GPS directory of every export format,
and not into the export's XMP, which never carried a position.
**Metadata: None** drops it with the rest; there is no switch for the
location alone. The position is not kept in our own sidecar or the
index: it is read from the XMP at each export, on the export's worker
(the window's thread reads nothing, which matters for thousands of
frames on a network share), and it is part of the export's fingerprint
only when there is one, so no existing export is made again. Our own
XMP writer already left another tool's GPS fields alone; a test and the
fuzz target now hold it to that.

**Left.** The command line's develop and stack commands read no sidecar
at all, so they carry no position, as they carry no rating. A merged
picture does not inherit its frames' positions. Nothing shows a
position in the window yet.
