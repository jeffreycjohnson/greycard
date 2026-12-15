# §920. Another program's package is not walked

A Lightroom import added a disk's top folders as roots, and the walk
below one went into an Apple Photos library: its previews, thumbnails,
and derivatives came in as several hundred thousand frames beside the
fifty-odd thousand the catalog held (issue 642). A macOS package is a
folder the Finder shows as one file, and what is inside belongs to the
program that made it.

**The rule.** A walk below a root passes over a folder whose name ends
in one of eight extensions (`decode::PACKAGE_EXTENSIONS`): Apple
Photos' library and the one it migrated from, iPhoto's, Aperture's,
Lightroom's previews and catalog data, and iMovie's and Final Cut
Pro's libraries. The name alone is asked, in any case and on every
platform, since such folders reach Linux and Windows on a share or a
disk from a Mac. Every walk that finds frames or folders asks it
(`decode::is_passed_over`): the index, the tree, the import, and the
archive. It is asked of the folders a walk finds, never of the folder
it was given, so a package added as a root or opened by hand is still
read.

**What is not on the list.** `.app` and `.bundle`, which a photographer
may give a folder of pictures, and a Capture One catalog, which may
hold originals managed there that are wanted here.

**The rows already made.** An index built before this holds the rows.
A root's first finished walk forgets every row below it that lies in a
package, missing or not, and writes a mark for the root in the
library's `meta` table in the same transaction. After the mark a row
inside a package is one the user opened by hand, and stays. Only index
rows go: ratings, labels, keywords, and versions live in the sidecars,
collections name frames by hash, and the archive writes owed are kept.

**Left for later.** A root that is a package, or lies in one, is still
absorbed by a parent root added after it, and then no walk reaches its
frames; the backlog has the line.
