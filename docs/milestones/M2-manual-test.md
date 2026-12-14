# M2, "reliable": your test by hand, simulated half

*For the user. About 15 minutes, on the PC of `M1-manual-test.md`, installed, with its stick out: `make run64-pc PC_STICK=no`. `make handtest64-test` types steps 1 to 4 on the same PC; `make sysrq64-test` presses step 5's key.*

Part of M2 needs nobody: 24 hours of work with faults injected at random times. A session runs it and shows you the end.

## 1. Services started again under you

| Type | You should see |
|---|---|
| `service list` | About 40 lines, most of them `running`; `absent` is hardware this PC does not have |
| `service restart fs`, then `cat keep` | `hello`: the files are there |
| `service restart net`, wait 5 seconds, then `netinfo` | `address  10.0.2.15/24` again |
| `service restart display` | The screen is drawn again, with the terminal where it was |

## 2. A service killed

| Type | You should see |
|---|---|
| `service kill dev`, then `service status dev` | `dev running, restarted once, watched` |

## 3. The first service hangs

| Type | You should see |
|---|---|
| `service stall init` | `init does nothing from now on` |
| `cat keep` | `hello`. Within half a minute init is found hung and started again |
| The WSL terminal `make run64-pc` was typed in | `[keeper] init does not answer - stopping it` |

## 4. A setting and a file are kept

| Do | You should see |
|---|---|
| `setting set test.hand yes`, `write after reboot` | |
| The power button: the window's menu, Machine, Power Down | The window closes |
| `make run64-pc PC_STICK=no`, then `setting get test.hand` and `cat after` | `yes`, and `reboot` |

## 5. The key that shows the kernel's state

1. Click in the window, then press Ctrl+Alt+SysRq (SysRq is the Print Screen key). Windows may keep that key for itself: then skip this step, and say so.
2. The WSL terminal shows what each processor is doing. TheTaaJ goes on.

## The answer

- All worked: say "M2's simulated half is done".
- Something did not: say which step and what you saw.
