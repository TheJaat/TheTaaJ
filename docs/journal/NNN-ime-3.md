# ime-3: Korean typed on the two-set layout (K234)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-10/11: development only). Stacked on `desktop-18`. Boot tests: for a night test.*

## What was missing

K234 asks for input methods for Chinese, Japanese, Korean and the Indian scripts. ime-1 made the framework and pinyin; ime-2 added Devanagari. Korean and Japanese were left: ime-1's own comment lists "Korean jamo to syllables" as a method for later. Every branch, the mailbox and docs/items were searched first (`git log --remotes=origin -G` for hangul, jamo, dubeolsik, hiragana, romaji): nothing had begun either.

Korean comes first: it needs no dictionary. Its syllables are made from the keys by rules, and Unicode lays them out by arithmetic.

## What changed

- **`input::hangul`** (new, host-tested):
  - `jamo(key)`: the two-set layout (dubeolsik, KS X 5002), the layout of every Korean keyboard, on a US keyboard's keys. Shift gives the five tense consonants (ㅃ ㅉ ㄸ ㄲ ㅆ) and ㅒ ㅖ; any other capital is its small letter's jamo.
  - `syllables(keys)`: the keys put together as Korean input methods do. An initial, a vowel and perhaps a final make a block. Two vowels that make one join (7 pairs, ㅗ ㅏ: ㅘ); two finals that make one join (11 pairs, ㄹ ㄱ: ㄺ). A vowel after a final takes it as its own initial (갑, then ㅏ: 가바), only the second half of a double one (갉, then ㅏ: 갈가). A consonant that can't be a final (ㄸ ㅃ ㅉ) or join one starts a new syllable. A jamo that makes no block stands alone (the compatibility jamo, U+3131 to U+3163). Each syllable knows the key it begins at.
  - `hangul(keys)`: as UTF-8, a block by Unicode's arithmetic (U+AC00 + (initial x 21 + vowel) x 28 + final), so every one of the 11172 can be typed.
  - Worked out from the keys each time, not kept as state: Backspace takes back exactly the last jamo, with nothing to undo.
- **`input::ime`'s third method, `Method::Hangul`** (`hangul`, or `korean`):
  - **Committed as finished:** only the syllable being typed is composed. When a key begins another syllable, the ones before it can't change any more, and are committed at once. So text appears in the window as it is typed, as Korean input methods do, unlike pinyin, which waits for a candidate.
  - **Keys:** letters are jamo; space commits the syllable and a space; Enter commits it (Enter again goes to the window); a digit or a sign commits it and then itself ("." after 요 gives "요."); Backspace takes back a jamo; Escape forgets the syllable. With nothing composed, every key goes to the window.
- **`ime`, the program:** `ime hangul &`. Its window shows the syllable being typed in Hangul (not the Latin keys), and "space or Enter: 녕".

## Bugs

1. **My first test expected the wrong commit** (found by the test, before any boot).
   - **Evidence:** `hangul_commits_each_syllable_as_it_is_finished` expected 안 to be committed at 녕's ㅕ; the machine committed it one key earlier, at the second ㄴ.
   - **Cause:** the test was wrong, not the machine. After 안, a second ㄴ can't join 안's final, so it starts a syllable of its own, and a vowel after it takes only that ㄴ: 안 can't change any more once the second ㄴ is typed. Committing it there is what Korean input methods do.
   - **Fix:** the test now expects the commit at the second ㄴ, and checks the case where a final *does* move (가, ㅂ, then ㅏ: 가 committed at the ㅏ, 바 composed).
   - **Proof:** `cd input && cargo test`: 100 passed.

## Limits

- **No hanja** (Chinese characters for Korean words): rare in today's Korean; a dictionary, as pinyin's, is a later step.
- **Old Hangul** (archaic jamo, U+1100 conjoining forms) isn't typed: the two-set layout has no keys for it.
- **One method at a time,** as ime-1 made it: switching between pinyin, Devanagari and Hangul means starting `ime` again with another name.
- **The font has KS X 1001's 2350 syllables,** all Korean text in practice. A rarer syllable is typed right but shown as a box (tools/make-fonts.py's choice, K117).
- **An arrow key while a syllable is composed is held,** as the other methods hold keys that aren't theirs; Korean input methods commit the syllable and move. The framework can't both commit and pass a key in one outcome yet.

## Testing note

- **Host:**
  - `cd input && cargo test`: 100 passed.
    - `input::hangul`'s 6: words as a Korean keyboard types them (안녕하세요, 한국어, 감사합니다, 사랑해, 완료, 의자, 귀엽다, 쌍, 예굿); finals moving on to a vowel (가바, 갈가, 읽어, 없어, 업서); lone jamo; the tables Unicode's (가 and 힣 at the ends, every key a jamo of the tables); where each syllable begins; any keys at all bounded and never panicking.
    - `ime`'s new `hangul_commits_each_syllable_as_it_is_finished`: 안 committed at the second ㄴ, 가 at the vowel that takes its final, a sentence with a space and a full stop as the window gets it, Enter, Backspace a jamo, Escape, bounded keys.
  - `cd ttf && cargo test --test ime_words`: 2 passed. The new `the_hangul_methods_words_are_in_the_disks_font` types a sentence ("안녕하세요. 한국어로 씁니다! 감사합니다") and checks each syllable, and each jamo the layout types, is in `fonts/disk/NotoSansCJK-Regular.ttf`.
  - `make user64` and `make unsafe-check` (x86_64 and AArch64): passed. `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test's ime step could start `ime hangul`, turn it on with Ctrl+Space over the terminal, type "dkssud" and space, and require the terminal to show 안녕 (a screendump, or the display's `[display] the input method typed "안"` lines). Not added tonight (development only).
