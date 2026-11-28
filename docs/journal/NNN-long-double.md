# Long doubles to the last bit: decimal strtold and %Lf

*Journal entry #NNN · J33's second half (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "`%a` in printf; long double done properly (`strtold`, `%Lf`)". The hexadecimal half came first. This is the decimal half, so J33 is done.*

## What was wrong

A long double holds more than a double: the x87's 64 bits of mantissa on the PC, and IEEE's 113 on AArch64. Both ways in and out of decimal text went through a double:

- **`strtold("12.345")`** read the text into the nearest double and widened it. That is right only to a double's 53 bits. Beyond a double's range (`1e400`, `1e-400`) it gave infinity or 0.
- **`printf("%Lf")`** printed the double nearest the number: the x87's last 11 bits, and AArch64's last 60, were lost. Anything beyond a double's range came out as `inf` or `0`.

## What it is now

- **`strtold` reads decimal text exactly** (`libc/c/float.c`):
  - The digits become one big integer D, in 32-bit limbs; the text says D times 10^k.
  - For k of 0 or more, D is multiplied by 10^k.
  - For a negative k, D is shifted left until the quotient will have more bits than the long double keeps, then divided by 10^9 at a time. Each remainder that is not 0 sets a "sticky" bit: the true value lies just above what is kept.
  - The top 128 bits and the sticky bit then go through `round_hex`, the rounding hexadecimal text already uses. It rounds once, to nearest, ties to even, at the long double's precision, a subnormal's included.
  - Past the first 12 000 significant digits, only whether any digit is not 0 is kept, in the sticky bit. A number exactly halfway between two long doubles never has more digits than that (the longest, a subnormal's on AArch64, has about 11 500), so the rest can only say which side of a halfway point the text is.
  - Text beyond 10^4934 or below 10^-4970 is infinity or 0 straight away, with ERANGE.
- **printf prints a long double's exact digits.** `%f %e %g` (and `%F %E %G`) take the number as `struct binary`, the same unpacking `%a` uses, from a double or from either CPU's long double. The exact-digit expansion that doubles already had now works on a 128-bit mantissa. Its limbs and digits are sized for each number, on the stack: a double never needs more than about a kilobyte, and only the extreme long doubles need 16 KiB. Exponents can have four digits (`e+4932`).
- **`sscanf("%Lf")`** uses `strtold`, so it is exact too.

The cost: digit for digit, an extreme exponent is big arithmetic. `strtold("1e-4900")` is about 300 000 limb steps, a tenth of a millisecond. Ordinary numbers are a few limbs.

## The numbers

libc-test, before (J32, J88) and now:

| | x86_64 | AArch64 |
|---|---|---|
| Before | 279 of 419, 66.6% | 274, 65.4% |
| **Now** | **280, 66.8%** | **275, 65.6%** |

`functional/strtold` passes on both CPUs. On AArch64 that is the 113-bit format, which the host can't check. Nothing that passed before fails. The baselines are updated.

## Checked

- **`make libc-test`:**
  - **`strtold: 76052 checks, all the same as the host's`** (new, `libc/c/float_test.c`). The host is x86_64 with glibc, whose long double is the x87's 80 bits as ours is, and whose strtold is correctly rounded. `float.c` is built with its names prefixed `taaj_`, and every text must give the same bits, the same end and ERANGE when the host gives it:
    - fixed cases: the largest and smallest long doubles and just past them, ties at 2^64 + 1, a tie decided by a digit 12 400 places down, signs, points, a bare `e`, hex, `inf` and `nan`;
    - 60 000 random texts of 1 to 45 digits, a quarter with an exponent anywhere from 10^-4990 to 10^4960;
    - 8000 random long doubles printed to 0 to 21 digits and read again, and printed to 21 and read back to the same bits.
  - **`format: 4147 checks, all the same as the host's printf`:** 1016 new, for 1000 random long doubles from the whole range (`%.21Lg`, `%Le`, `%.40Le`, `%Lg`, `%.0Le`, `%#.3Lg`, and widths), `%Lf` near 1, and the extremes:
    - `%.0Lf` of the largest long double: 4933 digits;
    - `%.400Le` of the smallest normal;
    - the smallest subnormal.
- **`make conformance64-test` and `make aarch64-conformance-test`:** the table above.
- **`boot64-test` and `aarch64-keys-test`.**
- The full `make test64` is for the night.

## Not done

- **Rounding modes.** printf and strtold always round to nearest, as Rust's parser does for doubles. glibc honours `fesetround` in both. libc-test doesn't ask.
- **Wide `wcstold`** goes through `strtold` (J11), so it is exact too. Wide printf (`%Lf` in `swprintf`) is still J11's open part.

## Testing note

| Do | You should see |
|---|---|
| A C program: `printf("%.25Lg\n", strtold("0.1", 0))` on x86_64 | `0.1000000000000000000013553` (the x87's nearest; a double's would be `0.1000000000000000055511151`) |
| `printf("%Le\n", strtold("1e4000", 0))` | `1.000000e+4000`, not `inf` |
| `printf("%Lg\n", 1e-4940L)` | `1e-4940`: a subnormal, beyond any double |
| `make libc-test` | `strtold: 76052 checks, all the same as the host's` |

Automated: `make libc-test` (in `make kernel64-test`), `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).
