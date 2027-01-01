"""Second opinion: mark the words on which two models disagree, and keep what the other one heard."""

from __future__ import annotations

from collections import Counter, defaultdict
from itertools import pairwise
from math import inf
from statistics import median

from ..matching import SequenceMatcher
from ..readings import Difference, differences
from .words import PAUSE_MS, Alone, Reading, Word, compared, normal, units

_MANY = 4  # as many missing words in a row are more than a slip
_LONGER_MS = 800
_APART_MS = 500  # a whole sentence that is so far from the next words is one of its own
_CLEAR_MS = 200  # so much nearer to the next speaker, words are his
_SURE = 3  # as many words of one speaker say which label the second model gave him
_HOLE_MS = 800  # so long is nobody silent between two words of a sentence
_SILENT_MS = 500  # as much silence around words in such a hole says that they may be another's
_NEAR = 4  # words on each side that say how far the clocks of the models are apart
_BESIDE_MS = 150  # two models put the same word at nearly the same time


def _span(words: list[Word]) -> int:
    return max(w.end_ms for w in words) - min(w.start_ms for w in words) if words else 0


def _same_people(primary: list[Word], second: list[Word]) -> dict[str, str]:
    """Which speaker of the first model is meant by a label of the second one. Left out where the words do not settle it."""
    votes: dict[str, Counter[str]] = defaultdict(Counter)
    mine, theirs = compared(w.text for w in primary), compared(w.text for w in second)
    for block in SequenceMatcher(None, mine, theirs, autojunk=False).get_matching_blocks():
        for a, b in zip(primary[block.a : block.a + block.size], second[block.b : block.b + block.size], strict=True):
            if a.speaker and b.speaker:
                votes[b.speaker][a.speaker] += 1
    first = {label: count.most_common(1)[0] for label, count in votes.items()}
    return {label: who for label, (who, hits) in first.items() if hits >= _SURE and hits >= 0.8 * votes[label].total()}


def _turns(words: list[Word]) -> list[list[Word]]:
    """Words cut where the speaker changes or falls silent."""
    out: list[list[Word]] = []
    for word in words:
        if out and word.speaker == out[-1][-1].speaker and word.start_ms - out[-1][-1].end_ms <= PAUSE_MS:
            out[-1].append(word)
        else:
            out.append([word])
    return out


def _on_one_clock(primary: list[Word], second: list[Word]) -> dict[int, float]:
    """The middle of each word of the second model on the clock of the first one, as the words tell that both have, by id."""
    blocks = SequenceMatcher(None, compared(w.text for w in primary), compared(w.text for w in second), autojunk=False)
    both = [
        (b.b + k, second[b.b + k].middle - primary[b.a + k].middle) for b in blocks.get_matching_blocks() for k in range(b.size)
    ]
    out, near = {}, 0
    for n, word in enumerate(second):
        while near + 1 < len(both) and abs(both[near + 1][0] - n) <= abs(both[near][0] - n):
            near += 1
        late = median(d for _, d in both[max(0, near - _NEAR) : near + _NEAR + 1]) if both else 0
        out[id(word)] = word.middle - late
    return out


class _Borders:
    """Words that only the second model heard, where the first one has a change of speaker or a pause: whose are they?

    Only the labels of the second model can say it. It may give none, or the same one to everybody. Then its words are given to
    nobody, however near to somebody's words they are: a quick answer comes a tenth of a second after the question."""

    def __init__(self, primary: list[Word], second: list[Word], all_second: list[Word] | None = None) -> None:
        self.primary, self.second = primary, second
        everything = all_second or second
        self.people = _same_people(primary, everything)
        self.tells = len({w.speaker for w in everything if w.speaker}) > 1
        self.named = any(w.speaker for w in primary)  # otherwise nobody is named, and nothing can be put in a wrong mouth
        self.middle = _on_one_clock(primary, second)

    def _gaps(self, turn: list[Word], first: int, last: int) -> tuple[float, float]:
        """How far these words are from what the second model heard before and behind them. Its own clock counts."""
        front = turn[0].start_ms - self.second[first - 1].end_ms if first else inf
        behind = self.second[last].start_ms - turn[-1].end_ms if last < len(self.second) else inf
        return front, behind

    def _beside(self, at: int) -> tuple[str | None, str | None]:
        """Who speaks before and behind this place, for the first model."""
        front = self.primary[at - 1].speaker if at else None
        return front, self.primary[at].speaker if at < len(self.primary) else None

    def _owner(self, turn: list[Word], people: tuple[str | None, str | None], first: int, last: int) -> str | None:
        """Whose words these are, as far as the labels settle it. people: who speaks before and behind them in the first."""
        label = turn[0].speaker
        if not label or not self.tells:
            return None
        who = self.people.get(label)
        labels = self.second[first - 1].speaker if first else None, self.second[last].speaker if last < len(self.second) else None
        beside = {person for other, person in zip(labels, people, strict=True) if other == label}
        if who:  # beside words with the same label the first model must have the same person, or the labels are not to be trusted
            return who if beside <= {who} else None
        return beside.pop() if labels[0] != labels[1] and len(beside) == 1 else None

    def _goes(self, turns: list[list[Word]], number: int, at: int, first: int, last: int) -> tuple[bool, bool]:
        """Whether these words can go with the word before this place, and with the one behind it: only words of the same person,
        and only if nobody else speaks in between."""
        front, behind = self._beside(at)
        owners = [self._owner(turn, (front, behind), first, last) for turn in turns]
        mine = owners[number]
        before = mine is not None and mine == front and all(o == mine for o in owners[:number])
        return before, mine is not None and mine == behind and all(o == mine for o in owners[number:])

    def alone(self) -> dict[int, list[Alone]]:
        """What belongs to no word of the first model, such as a whole answer that it missed, by the word in front of it."""
        out: dict[int, list[Alone]] = {}

        def add(word: int, turn: list[Word], at: int, owner: str | None) -> None:
            out.setdefault(max(0, word), []).append(Alone(turn, self._somebody(owner, at), ahead=word < 0))

        for run in differences([w.text for w in self.primary], [w.text for w in self.second]):
            if run.other_first == run.other_last:
                continue
            here = self.primary[run.first : run.last] if run.kind == "replace" else []
            at = run.first if run.kind == "replace" else self._place(run)
            first, last = run.other_first, run.other_last
            if here:
                for turn, who in self._besides(run):
                    before = [n for n in range(run.first, run.last) if self.primary[n].middle < self.middle[id(turn[0])]]
                    add(before[-1] if before else at - 1, turn, at, who)
                continue
            around = self.second[max(0, first - 1) : first] + self.second[last : last + 1]
            turns = _turns(self.second[first:last])
            for number, turn in enumerate(turns):
                near = min(self._gaps(turn, first, last))
                apart = near > PAUSE_MS or (len(turn) >= _MANY and near > _APART_MS)
                if self._border(at, first, last):
                    lonely = apart or (self.named and not any(self._goes(turns, number, at, first, last)))
                else:
                    # Within what one person says, only a label can say that these are another's words.
                    ours = first > 0 and all(t[0].speaker == around[0].speaker for t in turns[: number + 1])
                    theirs = last < len(self.second) and all(t[0].speaker == around[-1].speaker for t in turns[number:])
                    lonely = bool(turn[0].speaker and around) and all(w.speaker for w in around) and not ours and not theirs
                if lonely:
                    add(at - 1, turn, at, self._owner(turn, self._beside(at), first, last))
        return out

    def _besides(self, run: Difference) -> list[tuple[list[Word], str | None]]:
        """Of words that stand in place of others, the ones that nobody said there for the first model: those of a person whose
        words the others are not, and without a label those beside them in time, at a change of speaker or a pause."""
        here, there = self.primary[run.first : run.last], self.second[run.other_first : run.other_last]
        out, rest = [], []
        for turn in _turns(there):
            people = self._beside(run.first)[0], self._beside(run.last)[1]
            who = self._owner(turn, people, run.other_first, run.other_last)
            late = turn[0].middle - self.middle[id(turn[0])]
            start, end = turn[0].start_ms - late, turn[-1].end_ms - late
            over = min(end, max(w.end_ms for w in here)) - max(start, min(w.start_ms for w in here))
            if who is not None and over <= 0 and all(w.speaker and w.speaker != who for w in here):
                out.append((turn, who))
            elif who is None:
                rest += turn
        more = len(rest) - len(here)
        if not self.named or more <= 0:
            return out
        parts = _turns(here)
        edges = [self._border(run.first), *(True for _ in parts[1:]), self._border(run.last)]

        def beside(word: Word) -> float:
            """How far a word is from those it could stand for, over a border."""
            middle = self.middle[id(word)]
            if edges[0] and middle < here[0].start_ms:
                return here[0].start_ms - middle
            if edges[-1] and middle > here[-1].end_ms:
                return middle - here[-1].end_ms
            for front, behind in pairwise(parts):
                if front[-1].end_ms < middle < behind[0].start_ms:
                    return min(middle - front[-1].end_ms, behind[0].start_ms - middle)
            return 0

        far = sorted((w for w in rest if beside(w) > _BESIDE_MS), key=beside, reverse=True)[:more]
        chosen = {id(w) for w in far}
        groups: list[list[Word]] = []
        for before, word in pairwise([None, *rest]):
            if id(word) in chosen:
                if groups and before is groups[-1][-1]:
                    groups[-1].append(word)
                else:
                    groups.append([word])
        return out + [(turn, None) for some in groups for turn in _turns(some)]

    def _place(self, run: Difference) -> int:
        """The number of words of the first model before these."""
        return run.last if run.last == len(self.primary) and normal(run.said[-1]) != normal(self.primary[-1].text) else run.first

    def _somebody(self, who: str | None, at: int) -> Word | None:
        same = [n for n, w in enumerate(self.primary) if w.speaker == who] if who else []
        return self.primary[min(same, key=lambda n: abs(n - at))] if same else None

    def _border(self, at: int, first: int | None = None, last: int | None = None) -> bool:
        """Whether another person may have spoken here: the speaker changes, or nobody speaks for a while. first and last (not
        included): what the second model heard here. A shorter pause counts when these words fill only a part of it."""
        if not 0 < at < len(self.primary):
            return True
        front, behind = self.primary[at - 1], self.primary[at]
        silent = behind.start_ms - front.end_ms
        if front.speaker != behind.speaker or silent > PAUSE_MS:
            return True
        if first is None or last is None or silent < _HOLE_MS:
            return False
        return sum(self._gaps(self.second[first:last], first, last)) >= _SILENT_MS

    def before(self, at: int, first: int, last: int) -> int:
        """How many of these words of the second model go with the word in front of that place, and not with the next one."""
        turns = _turns(self.second[first:last]) if self._border(at, first, last) else []
        count = 0
        for number, turn in enumerate(turns):
            front, behind = self._goes(turns, number, at, first, last)
            if front == behind:
                before, after = self._gaps(turn, first, last)
                front = before <= after + _CLEAR_MS
            if not front:
                break
            count += len(turn)
        return count


def _shared(here: list[Word], there: list[Word], borders: _Borders) -> list[tuple[list[Word], list[Word]]]:
    """Words of several speakers with what the second model heard in their place, each speaker with his own."""
    people = borders.people if borders.tells else {}
    turns = _turns(here)
    out = []
    for turn, following in pairwise([*turns, []]):
        if not following:
            out.append((turn, there))
            break
        middle = (turn[-1].end_ms + following[0].start_ms) / 2
        after = lambda w, t=turn, f=following, m=middle: (  # noqa: E731
            people[w.speaker] == f[0].speaker
            if t[0].speaker != f[0].speaker and w.speaker in people
            else borders.middle[id(w)] >= m
        )
        cut = next((n for n, w in enumerate(there) if after(w)), len(there))
        out.append((turn, there[:cut]))
        there = there[cut:]
    return out


def mark(primary: list[Word], second: list[Word], more: list[list[int]] | None = None) -> int:
    """Set `differs` on words of the first model that the second one did not hear the same way, and `reading` to what it heard.

    What only the second one heard goes with the word next to it. At a change of speaker or in a pause it does so only where the
    labels say whose words they are, and otherwise it is kept in `alone`. Those times are added to `more`, also of a single
    word, because somebody has to listen: "Tidak" can be the whole answer. So are those where the second model heard much more.
    """
    if not any(units(w.text) for w in primary):
        if second and more is not None:
            more.append([min(w.start_ms for w in second), max(w.end_ms for w in second)])
        return 0
    marked = 0
    apart = _Borders(primary, second).alone()
    for at, some in apart.items():
        primary[at].alone += some
        for one in some:
            if more is not None:
                before = primary[at - 1].end_ms if one.ahead and at else 0 if one.ahead else primary[at].end_ms
                behind = primary[at] if one.ahead else primary[at + 1] if at + 1 < len(primary) else None
                start, end, _ = inside(one.words, before, behind.start_ms if behind else None)
                more.append([start, max(end, start + _HOLE_MS)])
    taken = {id(w) for some in apart.values() for one in some for w in one.words}
    everything, second = second, [w for w in second if id(w) not in taken]
    borders = _Borders(primary, second, everything)
    for run in differences([w.text for w in primary], [w.text for w in second], before=borders.before):
        here, there = primary[run.first : run.last], second[run.other_first : run.other_last]
        readings = [(here, Reading(list(run.said), there))]
        if [w.text for w in there] == list(run.said):
            readings = [(turn, Reading([w.text for w in some], some)) for turn, some in _shared(here, there, borders)]
        for some, reading in readings:
            for word in some:
                word.differs, word.reading = True, reading
            marked += len(some)
        if more is None or len(there) < _MANY:
            continue
        # One word against a sentence is not another hearing of the same sound. "RM5,000" and its words take as long.
        longer = _span(there) - _span(here)
        if run.kind == "insert" or (run.kind == "replace" and len(there) >= 2 * run.only_here and longer >= _LONGER_MS):
            more.append([min(w.start_ms for w in there), max(w.end_ms for w in there)])
    return marked


def inside(words: list[Word], low: int, high: int | None) -> tuple[int, int, bool]:
    """Start and end of these words, kept between the words of the first model around them, and whether the second model's clock
    was too far off to be used."""
    start, end = min(w.start_ms for w in words), max(w.end_ms for w in words)
    high = max(low, high) if high is not None else max(low, end)
    if start >= low - _CLEAR_MS and end <= high + _CLEAR_MS:
        start = min(max(start, low), high)
        return start, min(max(end, start), high), False
    long = min(end - start, high - low)
    start = min(max(start, low), high - long)
    return start, start + long, True


def _alike(some: list[Word], others: list[Word]) -> bool:
    blocks = SequenceMatcher(None, compared(w.text for w in some), compared(w.text for w in others), autojunk=False)
    return sum(b.size for b in blocks.get_matching_blocks()) * 2 >= min(len(some), len(others))


def keep_alone(held: list[Word], found: list[Word], start_ms: int, end_ms: int) -> None:
    """What only the second model heard in a second request, when the word it stands with is held already and was not taken."""
    here = {id(w) for w in held}
    known = [one.words for w in held for one in w.alone]
    for one in (one for w in found if id(w) not in here for one in w.alone):
        middle = (one.words[0].start_ms + one.words[-1].end_ms) / 2
        if not start_ms < middle < end_ms or any(_alike(one.words, words) for words in known):
            continue
        place = min(held, key=lambda w: (w.start_ms > middle, abs(w.start_ms - middle)), default=None)
        if place:
            one.ahead = place.start_ms > middle
            place.alone.append(one)


def make_room(held: list[Word], at: int, come: list[Word]) -> None:
    """Words of a second request go before `held[at]`. Where the second model had heard them the first time, they stand in the
    reading of the words beside the hole, and whoever takes that reading would have them twice. So they leave it."""
    for word in held[max(0, at - 1) : at + 1]:
        word.alone = [one for one in word.alone if not _alike(come, one.words)]
    beside = [w.reading for w in held[max(0, at - 1) : at + 1] if w.reading]
    for reading in dict.fromkeys(beside):
        first, last = at, at
        while first and held[first - 1].reading is reading:
            first -= 1
        while last < len(held) and held[last].reading is reading:
            last += 1
        same_words = SequenceMatcher(None, compared(w.text for w in come), compared(reading.said), autojunk=False)
        blocks = [b for b in same_words.get_matching_blocks() if b.size]
        if not blocks or sum(b.size for b in blocks) * 2 < min(len(come), len(reading.said)):
            continue  # other words
        start, end = blocks[0].b, blocks[-1].b + blocks[-1].size
        for words, said, neighbour in (
            (held[first:at], reading.said[:start], come[0]),
            (held[at:last], reading.said[end:], come[-1]),
        ):
            same = compared(w.text for w in words) == compared(said)
            rest = None if same else Reading(said, reading.words)
            for word in words:
                word.differs, word.reading = rest is not None, rest
            if said and not words and neighbour.reading is None:
                both = [*said, neighbour.text] if neighbour is come[0] else [neighbour.text, *said]
                neighbour.differs, neighbour.reading = True, Reading(both, reading.words)
