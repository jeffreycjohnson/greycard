# §915. The film data, downloaded on request

The Film section (§911) draws only when its data is on the machine:
32 files, about 12 MB, of spektrafilm's film and paper profiles and
the tables its model reads (§878). Until now there was no way to get
them but by hand. This adds the download.

**The license of three files.** §878 found three files the model
needs with no license of their own: the spectral upsampling table
(`luts/spectral_upsampling/irradiance_xy_tc.npy`), the lamp's heat
filter curve (`filters/heat_absorbing/schott/KG3.csv`), and the
neutral print filters (`filters/neutral_print_filters.json`). It
would not offer a pack while any was unstated. We now read them as
covered by the repository's own license, GPL-3.0-or-later, as any
file in a repository is that says nothing else, and greycard is
GPL-3.0-or-later too. The store records that reading as its own kind,
`FileLicense::Repository`, apart from a license a file states, and
the note written beside the pack says so file by file. We asked the
author on 2026-12-13 to confirm or add a line; if any of the three
turns out to have other terms, we credit or replace it. This
supersedes §878's refusal. An entry with a file still unstated, or
with no source, is still not offered.

**From upstream, at a pinned commit.** We host nothing. Each file is
fetched from the author's repository at the commit the pack is pinned
to, over HTTPS, its address built from constants alone, and every
file is checked against the size and SHA-256 the build carries.
Redirects stay on HTTPS. The third-party notices list the data among
what is downloaded on first use.

**The whole pack or nothing.** `greycard_ai::whole::fetch` takes a set
of files into one folder with the models' own downloader a file at a
time: the size cap, the resume, the hash before a file is kept. Files
land in a staging folder beside the pack's, which takes the pack's
name only when every file has passed, so a partial download never
reads as a pack. A stop, a wrong hash, or a wrong size leaves
nothing; a dropped connection keeps what came, and the next try
resumes. A pack already there whose pinned files all pass is never
fetched again or removed, whatever else sits in the folder; one that
fails them is replaced whole. Two fetches take turns through a lock
file, and where the lock cannot be taken the fetch is refused rather
than run unguarded, since a landing replaces a folder.

**Only when asked.** The one way in is the Download button on the
film data's line in Settings, under Models. Nothing fetches at start,
in an export, or from the command line. The download is a row in the
Jobs list with a Stop, which the models' rows do not have: the
downloader checks a stop flag before each request, after each read,
and through its retry waits, and a stoppable fetch reads with a ten
second timeout so a stalled host cannot hold it.

**No restart.** The engine's pack was read once and kept; it is now
read once and can be read again (`film::reload`), called only from
the fetch's thread when a pack lands. The window then installs the
section, and an edit with the film on is developed again.

**Left.** The repository's license text itself is not fetched; the
note beside the pack links it. A pack whose files pass but which does
not read (a profile added by hand) says so at every click and is
left alone. The Settings line, if open while the start's read is
still under way, keeps Download off until it is shown again.
