#!/usr/bin/env python3
"""Writes crypto/src/ed25519_table.rs (crypto-fast-1): the multiples of
Ed25519's base point B that its fixed-base multiplication looks up -
for i in 0..32 and j in 1..=8, j * 256^i * B, each as (y + x, y - x,
2d x y), affine, in field25519's five 51-bit limbs - and the constants
d, 2d and sqrt(-1). Python's integers, nothing else: the table can be
made again and compared (ed25519.rs's test also rebuilds it from B).

    python3 crypto/tools/ed25519-table.py > crypto/src/ed25519_table.rs
"""

P = 2**255 - 19
D = -121665 * pow(121666, P - 2, P) % P
SQRT_M1 = pow(2, (P - 1) // 4, P)
BY = 4 * pow(5, P - 2, P) % P


def recover_x(y):
    xx = (y * y - 1) * pow(D * y * y + 1, P - 2, P) % P
    x = pow(xx, (P + 3) // 8, P)
    if (x * x - xx) % P != 0:
        x = x * SQRT_M1 % P
    assert (x * x - xx) % P == 0
    if x & 1:
        x = P - x
    return x


B = (recover_x(BY), BY)


def add(p, q):
    (x1, y1), (x2, y2) = p, q
    t = D * x1 * x2 * y1 * y2 % P
    x3 = (x1 * y2 + x2 * y1) * pow(1 + t, P - 2, P) % P
    y3 = (y1 * y2 + x1 * x2) * pow(1 - t, P - 2, P) % P
    return (x3, y3)


def limbs(n):
    return [(n >> (51 * i)) & ((1 << 51) - 1) for i in range(5)]


def fe(n):
    return "Fe([" + ", ".join("0x%x" % l for l in limbs(n)) + "])"


print("//! Made by crypto/tools/ed25519-table.py (crypto-fast-1): do not edit.")
print("//! BASE[i][j] is (j + 1) * 256^i * B as (y + x, y - x, 2d x y).")
print()
print("use crate::field25519::Fe;")
print()
print("pub(crate) const D: Fe = %s;" % fe(D))
print("pub(crate) const D2: Fe = %s;" % fe(2 * D % P))
print("pub(crate) const SQRT_M1: Fe = %s;" % fe(SQRT_M1))
print("pub(crate) const BASE_X: Fe = %s;" % fe(B[0]))
print("pub(crate) const BASE_Y: Fe = %s;" % fe(B[1]))
print()
print("pub(crate) const BASE: [[[Fe; 3]; 8]; 32] = [")
row = B
for i in range(32):
    print("    [")
    q = row
    for j in range(8):
        x, y = q
        print("        [%s, %s, %s]," % (fe((y + x) % P), fe((y - x) % P), fe(2 * D * x * y % P)))
        q = add(q, row)
    print("    ],")
    for _ in range(8):
        row = add(row, row)
print("];")
