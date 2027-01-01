#!/bin/sh
# he-aac-vectors.sh FDK_BUILD FAAD_BUILD: remakes aac/testdata/he (K238's
# HE-AAC, m8-small-1). Run on a host, not on TheTaaJ.
#
# The signals are made here (tools/he-aac-signal.py: tones, a sweep
# through SBR's range and a little noise); fdk-aac's encoder (aac-enc,
# github.com/mstorsjo/fdk-aac) makes HE-AAC v1 and v2 ADTS files of them,
# and a reference decoder decodes each: fdk-aac's own (aac-dec) for the
# mono and PS files, faad2's (faad, github.com/knik0/faad2) for the
# channel pair files. fdk-aac's decoder gives other high bands than faad2
# and this decoder for a channel pair (both of which agree to 60-70 dB);
# faad2's PS gives other output than fdk-aac and this decoder (which
# agree to 60 dB). The reference kept is every 7th sample pair from our
# sample 4096 on, lined up with ours (fdk-aac's output starts 962 samples
# later than ours, faad2's at the same place), as 16-bit little-endian.
set -e
fdk=$1
faad=$2
here=$(dirname "$0")
out=$here/../aac/testdata/he
tmp=$(mktemp -d)
python3 "$here/he-aac-signal.py" "$tmp/st44.wav" 44100 2 1.0
python3 "$here/he-aac-signal.py" "$tmp/mo44.wav" 44100 1 1.0
python3 "$here/he-aac-signal.py" "$tmp/mo32.wav" 32000 1 0.6
python3 "$here/he-aac-signal.py" "$tmp/st48.wav" 48000 2 0.6
python3 "$here/he-aac-signal.py" "$tmp/dual44.wav" 44100 -2 1.0
"$fdk/aac-enc" -t 5 -r 32000 "$tmp/mo44.wav" "$out/mono.aac"
"$fdk/aac-enc" -t 5 -r 24000 "$tmp/mo32.wav" "$out/mono32.aac"
"$fdk/aac-enc" -t 5 -r 64000 "$tmp/st44.wav" "$out/stereo.aac"
"$fdk/aac-enc" -t 5 -r 48000 "$tmp/st48.wav" "$out/stereo48.aac"
"$fdk/aac-enc" -t 5 -r 48000 "$tmp/dual44.wav" "$out/coupled.aac"
"$fdk/aac-enc" -t 29 -r 32000 "$tmp/st44.wav" "$out/ps.aac"
for n in mono mono32 ps; do
    "$fdk/aac-dec" "$out/$n.aac" "$tmp/$n.wav"
    python3 "$here/he-aac-signal.py" --reference "$tmp/$n.wav" 962 "$out/$n.ref"
done
for n in stereo stereo48 coupled; do
    LD_LIBRARY_PATH=$faad "$faad/faad" -q -o "$tmp/$n.wav" "$out/$n.aac"
    python3 "$here/he-aac-signal.py" --reference "$tmp/$n.wav" 0 "$out/$n.ref"
done
rm -r "$tmp"
