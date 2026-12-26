#!/bin/sh
# Does a lock on a file that was just made keep others out? In a container, for a folder shared from the Mac and for
# the container's own file systems. Needs Docker.   sh locks.sh
#   two programs    `flock FILE` makes and locks the file in one call; some seconds later a second program tries.
#                   Then the same with a file that was there before.
#   one program     one that makes and locks the file, and tries with a second handle after a second: what a host can
#                   do by itself.
set -eu
dir=$(mktemp -d "$PWD/locks.XXXXXX")
trap 'rm -rf "$dir"; docker volume rm deve-proj-locks >/dev/null 2>&1 || true' EXIT
cat > "$dir/two.sh" <<'SH'
dir=$1 wait=$2
round() { # how many of 20 the second program got
    for i in $(seq 20); do (flock -n "$dir/m.$i" sleep $((wait + 3))) & done
    sleep "$wait"; got=0
    for i in $(seq 20); do if flock -n "$dir/m.$i" true; then got=$((got + 1)); fi; done
    wait; echo "$got"
}
made=$(round); before=$(round)
echo "$dir, two programs, after $wait s: just made: got it $made of 20; there before: $before of 20"
rm -f "$dir"/m.*
SH
cat > "$dir/one.pl" <<'PL'
use Fcntl qw(:DEFAULT :flock);
my ($dir, $got, @h) = ($ARGV[0], 0);
for (1..20) { sysopen($h[$_], "$dir/s.$_", O_RDWR | O_CREAT) or die; flock($h[$_], LOCK_EX | LOCK_NB) or die }
sleep 1;
for (1..20) { open(my $g, "<", "$dir/s.$_") or die; $got++ if flock($g, LOCK_EX | LOCK_NB) }
print "$dir, one program, after 1 s: just made: got it $got of 20\n";
unlink glob "$dir/s.*";
PL
docker run --rm --name deve-proj-locks --cpus 2 -v "$dir":/shared -v deve-proj-locks:/ext4 debian:trixie-slim sh -c '
    for w in 1 3 6; do sh /shared/two.sh /shared $w; done
    mkdir /over
    for d in /ext4 /over; do sh /shared/two.sh $d 3; done
    for d in /shared /ext4 /over; do perl /shared/one.pl $d; done'
echo "on the Mac:"; perl "$dir/one.pl" "$dir"
