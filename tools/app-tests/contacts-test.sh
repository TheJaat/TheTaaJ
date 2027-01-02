#!/bin/sh
# contacts-test.sh - the address book, driven by keys (contacts-1, K309;
# docs/design/contacts.md). Laid out as tools/new-app.py's application
# tests are (app-template-1): `make contacts64-test` runs it, as
# `make app64-test APP=contacts` would.
#
#   1. `contacts &`: no folder yet, 0 contacts. Three made with Ctrl+N -
#      Ada Lovelace (a company, a phone), Grace Hopper (a company, a
#      phone, an email), Alan Turing (a phone) - each saved with Ctrl+S.
#   2. Search: "hopper" shows 1 of 3; Enter chooses it; its phone is
#      changed (Ctrl+A, the new number) and saved.
#   3. Delete: Alan Turing found; Ctrl+D asks; Escape keeps it; Ctrl+D
#      again, Shift+Tab to Delete, space: deleted - 2 left.
#   4. Export: Ctrl+E, the chooser's save (contacts.vcf), Enter.
#   5. Import: Ctrl+O, the chooser; import3.vcf - a vCard 3.0 file of two
#      contacts the host wrote (folded, escaped, TYPE= lists) - 4 in all.
#   6. A picture of the screen; Ctrl+Q.
#   7. Started again from the panel menu (Ctrl+Escape, "contacts"): the 4
#      read back from ~/Contacts (the console's session: /Contacts). Ctrl+Q.
#
# On the host: /contacts.vcf read strictly as vCard 4.0 (RFC 6350's
# grammar: CRLF, 75-octet folding, one VERSION:4.0 second in each card,
# FN in each; vobject's reader too, if this Python has it) and its two
# contacts as edited; the four files in /Contacts, one card each.
#
#   usage: contacts-test.sh IMAGE DISK LOG

set -u
IMAGE=$1
DISK=$2
LOG=$3
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

said() {
    grep -aEq "$1" "$LOG.text" || fail "$2"
}

keys() { python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"; }

[ -f "$DISK" ] || fail "no test disk at $DISK"
PICTURE="$LOG.window.ppm"
rm -f "$PICTURE" "$LOG.contacts.vcf"

# The file to import: vCard 3.0, as an older address book writes it -
# a folded NOTE, escaped commas, TYPE lists, a second card without UID.
printf '%s\r\n' \
    'BEGIN:VCARD' 'VERSION:3.0' 'UID:host-made-1' 'N:Hamilton;Margaret;;;' 'FN:Margaret Hamilton' \
    'ORG:MIT\, Instrumentation Lab' 'TEL;TYPE=WORK,VOICE:+1 617 555 0142' \
    'EMAIL;TYPE=INTERNET,pref:margaret@example.org' 'BDAY:1936-08-17' \
    'NOTE:Wrote the Apollo guidance software\; the on-board flight software was' \
    '  hers.' 'END:VCARD' \
    'BEGIN:VCARD' 'VERSION:3.0' 'N:Johnson;Katherine;;;' 'FN:Katherine Johnson' \
    'TEL;TYPE=HOME:+1 757 555 0118' 'ADR;TYPE=HOME:;;1 Langley Way;Hampton;VA;23681;USA' 'END:VCARD' \
    > "$LOG.import3.vcf"
"$TFSTOOL" rm "$DISK" import3.vcf > /dev/null 2>&1
"$TFSTOOL" put "$DISK" import3.vcf "$LOG.import3.vcf" > /dev/null || fail "could not put import3.vcf"

# 1. Three contacts. After Ctrl+N the name has the focus; Tab goes to the
#    company, then each phone's kind and number, then each email's.
steps="$(keys 'contacts &') ret see:[contacts],window,open"
steps="$steps ctrl-n next:[contacts],new,contact $(keys 'Ada Lovelace') tab $(keys 'Analytical Engines') tab tab $(keys '+44 20 7946 0001') ctrl-s next:[contacts],saved,a,contact"
steps="$steps ctrl-n next:[contacts],new,contact $(keys 'Grace Hopper') tab $(keys 'Navy') tab tab $(keys '+1 555 0100') tab tab tab tab tab tab $(keys 'grace@example.org') ctrl-s next:[contacts],saved,a,contact"
steps="$steps ctrl-n next:[contacts],new,contact $(keys 'Alan Turing') tab tab tab $(keys '+44 161 555 0199') ctrl-s next:[contacts],saved,a,contact"
# 2. Search, choose, change a phone.
steps="$steps ctrl-f $(keys 'hopper') next:[contacts],search:,1,of,3,shown ctrl-j next:[contacts],chose,the,search's,first"
steps="$steps tab tab tab ctrl-a $(keys '+1 555 0199') ctrl-s next:[contacts],saved,a,contact"
# 3. Delete, asked first: kept once, then deleted.
steps="$steps ctrl-f ctrl-a backspace next:[contacts],search:,3,of,3,shown $(keys 'turing') next:[contacts],search:,1,of,3,shown ctrl-j next:[contacts],chose,the,search's,first"
steps="$steps ctrl-d next:[contacts],asked:,delete esc next:[contacts],kept,the,contact"
steps="$steps ctrl-d next:[contacts],asked:,delete shift-tab spc next:[contacts],deleted,a,contact:,2,in,all"
steps="$steps ctrl-f ctrl-a backspace next:[contacts],search:,2,of,2,shown"
# 4. Export through the chooser: its save, contacts.vcf offered.
steps="$steps ctrl-e next:[chooser],choice,1,for,window ret next:[contacts],exported,2,contacts"
# 5. Import the host's vCard 3.0 file.
steps="$steps ctrl-o next:[chooser],choice,2,for,window $(keys 'import3.vcf') ret next:[contacts],imported,2,contacts"
# 6. The picture (the display shows what was drawn at its next frame).
steps="$steps pause !screendump,$PICTURE ctrl-q next:[contacts],closed"
# 7. Again, from the panel menu: the four read back.
steps="$steps ctrl-esc see:menu,opened $(keys 'contacts') next:chosen,Contacts ret next:[contacts],window,open ctrl-q next:[contacts],closed"
steps="$steps $(keys 'echo == end ==') ret ~"

echo "Booting x86_64 to drive the address book (log: $LOG)..."
DISK="$DISK" SMP=2 KEYS="$steps" "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 150

tr -d '\r' < "$LOG" > "$LOG.text"
grep -aq '^== end ==$' "$LOG.text" || fail "the steps did not all run"
grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$LOG.text" && fail "the kernel stopped"
grep -a 'has not answered for' "$LOG.text" && fail "a service stopped answering during the test"
said '\[contacts\] window open, 720x480; 0 contacts' "contacts did not open its window, empty"
said '\[contacts\] saved a contact: 1 phones, 0 emails; 1 in all' "Ada Lovelace was not saved"
said '\[contacts\] saved a contact: 1 phones, 1 emails; 2 in all' "Grace Hopper was not saved with her email"
said '\[contacts\] saved a contact: 1 phones, 0 emails; 3 in all' "Alan Turing was not saved"
said '\[contacts\] search: 1 of 3 shown' "the search did not find one of three"
[ "$(grep -acE '\[contacts\] saved a contact: 1 phones, 1 emails; 3 in all' "$LOG.text")" -eq 1 ] || fail "the changed phone was not saved once"
said '\[contacts\] kept the contact' "Escape at the question deleted (or did not ask)"
said '\[contacts\] deleted a contact: 2 in all' "the contact was not deleted after the question"
said '\[chooser\] choice 1: /contacts\.vcf saved' "the chooser did not put contacts.vcf in place"
said '\[contacts\] exported 2 contacts' "contacts did not export two contacts"
said '\[contacts\] imported 2 contacts \(0 refused, 0 already here, [0-9]+ properties dropped\); 4 in all' "the vCard 3.0 file's two contacts were not imported"
said '\[display\] menu: start contacts' "the panel menu's entry did not start contacts"
said '\[contacts\] read 4 contacts \(0 read only, 0 files not read\)' "the four contacts were not read back"
said '\[contacts\] window open, 720x480; 4 contacts' "contacts, started again, did not show the four"
[ "$(grep -ac '\[contacts\] closed' "$LOG.text")" -eq 2 ] || fail "contacts did not close twice"
# Privacy: the log has counts, never a name, number or address.
grep -aE '\[contacts\].*(Lovelace|Hopper|Turing|Hamilton|Johnson|555|example\.org)' "$LOG.text" && fail "contacts put personal data in the log"
[ -s "$PICTURE" ] || fail "no picture of the screen"

# The export, read on the host.
"$TFSTOOL" get "$DISK" contacts.vcf > "$LOG.contacts.vcf" 2> /dev/null || fail "no contacts.vcf on the disk"
"$TFSTOOL" ls "$DISK" Contacts > "$LOG.folder" 2> /dev/null || fail "no Contacts folder on the disk"
systemd-run --user --scope -q -p MemoryMax=1G python3 -I - "$LOG.contacts.vcf" "$LOG.folder" <<'PY' || fail "the export or the folder is not as it should be"
import re, sys
data = open(sys.argv[1], "rb").read()
def bad(why):
    sys.exit("contacts-test: " + why)
if not data.endswith(b"\r\n") or b"\n" in data.replace(b"\r\n", b""):
    bad("lines do not all end in CRLF")
physical = data[:-2].split(b"\r\n")
for line in physical:
    if len(line) > 75:
        bad("a line of %d octets (RFC 6350 3.2: 75 at most)" % len(line))
    if any(b < 0x20 and b != 9 for b in line) or b"\x7f" in line:
        bad("a control character in a line")
text = data.decode("utf-8")  # raises on bad UTF-8: strict
lines = []
for line in text[:-2].split("\r\n"):
    if line[:1] in (" ", "\t"):
        if not lines:
            bad("a continuation line first")
        lines[-1] += line[1:]
    else:
        lines.append(line)
NAME = re.compile(r"^(?:[A-Za-z0-9-]+\.)?[A-Za-z0-9-]+(?:;[A-Za-z0-9-]+=(?:\"[^\"]*\"|[^\";:]*)(?:,(?:\"[^\"]*\"|[^\";:]*))*)*:")
cards, card = [], None
for line in lines:
    if not NAME.match(line):
        bad("not a content line: %r" % line)
    if line == "BEGIN:VCARD":
        if card is not None:
            bad("BEGIN inside a card")
        card = []
    elif line == "END:VCARD":
        if card is None:
            bad("END outside a card")
        cards.append(card)
        card = None
    elif card is None:
        bad("a line outside a card")
    else:
        card.append(line)
if card is not None or len(cards) != 2:
    bad("not two whole cards: %d" % len(cards))
for c in cards:
    if c[0] != "VERSION:4.0":
        bad("VERSION:4.0 is not right after BEGIN")
    if sum(1 for l in c if l.startswith("FN")) != 1:
        bad("a card without exactly one FN")
    if sum(1 for l in c if l.startswith("UID:")) != 1:
        bad("a card without exactly one UID")
names = sorted(next(l for l in c if l.startswith("FN")).split(":", 1)[1] for c in cards)
if names != ["Ada Lovelace", "Grace Hopper"]:
    bad("the exported names are %r" % names)
grace = next(c for c in cards if "FN:Grace Hopper" in c)
ada = next(c for c in cards if "FN:Ada Lovelace" in c)
for want, card in (("TEL;TYPE=cell:+1 555 0199", grace), ("EMAIL:grace@example.org", grace), ("ORG:Navy", grace),
                   ("TEL;TYPE=cell:+44 20 7946 0001", ada), ("ORG:Analytical Engines", ada)):
    if want not in card:
        bad("%r is not in its card: %r" % (want, card))
if any("555 0100" in l for l in grace):
    bad("the old phone is still there")
try:
    import vobject
except ImportError:
    vobject = None
if vobject is not None:
    read = list(vobject.readComponents(text))
    if sorted(str(v.fn.value) for v in read) != names:
        bad("vobject reads other names")
# tfstool ls: "  NAME   SIZE" a line, then a count.
files = [l.split()[0] for l in open(sys.argv[2]).read().split("\n") if l.split() and l.split()[0].endswith(".vcf")]
if len(files) != 4:
    bad("%d files in /Contacts, not 4" % len(files))
print("contacts-test: the export is strict vCard 4.0 (%d lines), %s; 4 files in /Contacts" % (len(lines), "vobject read it too" if vobject else "vobject is not here"))
PY
echo "contacts: 3 made, one found and changed, one deleted after asking, 2 exported (strict vCard 4.0), 2 imported from vCard 3.0, 4 read back after a restart"
exit 0
