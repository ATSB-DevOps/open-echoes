"""Translation in batches, and output that must say where it comes from."""

from __future__ import annotations

import pytest
from fake_api import Reply


def segments(count: int, text: str = "Ayat nombor {n} tentang bayaran") -> list[dict]:
    return [{"id": f"db-{n}", "idx": n, "speaker": "Speaker 1", "text": text.format(n=n)} for n in range(count)]


def test_long_transcripts_go_in_batches_with_the_lines_before_as_context(api, run):
    source = segments(100)
    result = run("translate", {"target_language": "en", "source_language": "ms", "segments": source})
    calls = api.purpose_calls("translate")
    assert [len(c["segments"]) for c in calls] == [40, 40, 20]
    assert calls[0]["before"] == [] and calls[1]["before"] == [s["text"] for s in source[36:40]]
    assert calls[0]["source_language"] == "ms"
    assert [s["segment_id"] for s in result["segments"]] == [s["id"] for s in source]
    assert result["segments"][41] == {
        "segment_id": "db-41",
        "text": "»AYAT NOMBOR 41 TENTANG BAYARAN",
        "model_call_id": "translate-2",
    }


def test_only_missing_segments_are_asked_for_again(api, run):
    def forgetful(data, count):
        out = [{"id": s["id"], "text": "EN " + s["text"]} for s in data["segments"]]
        return {"segments": [s for s in out if count > 1 or s["id"] not in ("s2", "s7")]}

    api.on["translate"] = forgetful
    source = segments(10)
    result = run("translate", {"target_language": "en", "segments": source})
    assert [[s["text"] for s in c["segments"]] for c in api.purpose_calls("translate")][1] == [
        source[1]["text"],
        source[6]["text"],
    ]
    assert [s["text"] for s in result["segments"]] == ["EN " + s["text"] for s in source]


def test_a_segment_that_never_comes_fails_the_job_instead_of_vanishing(api, run):
    api.on["translate"] = lambda data, count: {
        "segments": [{"id": s["id"], "text": "ok"} for s in data["segments"] if "nombor 3 " not in s["text"]]
    }
    failure = run.fails("translate", {"target_language": "en", "segments": segments(6)})
    assert failure["code"] == "translation_incomplete" and "1 of 6" in failure["message"]
    assert len(api.purpose_calls("translate")) == 4


def test_a_batch_that_the_api_refuses_is_cut_smaller_until_only_the_bad_line_is_left(api, run):
    def strict(data, count):
        # The API answers 502 when any id is missing. Here the model drops line 17 unless it is asked for alone.
        if len(data["segments"]) > 1 and any("nombor 17 " in s["text"] for s in data["segments"]):
            raise Reply(502, "model_output_invalid", "The model's answer did not have the expected form.")
        return {"segments": [{"id": s["id"], "text": "EN " + s["text"]} for s in data["segments"]]}

    api.on["translate"] = strict
    source = segments(40)
    result = run("translate", {"target_language": "en", "segments": source})
    assert [s["text"] for s in result["segments"]] == ["EN " + s["text"] for s in source]
    assert [len(c["segments"]) for c in api.purpose_calls("translate")] == [40, 10, 10, 10, 10, *[1] * 10]


def test_a_service_that_only_gives_unusable_answers_is_named(api, run):
    def broken(data, count):
        raise Reply(502, "model_error", "The model stopped before it was finished.")

    api.on["translate"] = broken
    failure = run.fails("translate", {"target_language": "en", "segments": segments(2)})
    assert failure["code"] == "model_error" and failure["retryable"]


def test_invented_doubled_and_empty_ids_never_reach_another_segment(api, run):
    def muddled(data, count):
        if count > 1:
            return {"segments": [{"id": s["id"], "text": f"right {s['text'][12]}"} for s in data["segments"]]}
        return {"segments": [
            {"id": "s9", "text": "invented"}, {"id": "s1", "text": "one"}, {"id": "s1", "text": "two"},
            {"id": "s2", "text": "  "}, {"id": "s3", "text": "right 2"}, "nonsense",
        ]}  # fmt: skip

    api.on["translate"] = muddled
    result = run("translate", {"target_language": "en", "segments": segments(3)})
    assert [s["text"] for s in result["segments"]] == ["right 0", "right 1", "right 2"]
    assert [len(c["segments"]) for c in api.purpose_calls("translate")] == [3, 2]


def test_numbers_and_codes_stay_as_they_are_without_a_model(api, run):
    source = [{"id": "a", "text": "INV-2024-001"}, {"id": "b", "text": "1,250.00"}]
    result = run("translate", {"target_language": "ta", "segments": source})
    assert result["segments"] == [{"segment_id": s["id"], "text": s["text"], "model_call_id": None} for s in source]
    assert api.calls == []


def test_summary_points_cite_real_segments(api, run):
    result = run("summary", {"language": "en", "segments": segments(3)})
    assert result == {
        "points": [{"text": "A point", "segment_ids": ["db-0"]}],
        "model_call_ids": ["summary-1"],
        "rejected": 0,
        "invented": 0,
    }


def test_points_with_invalid_citations_are_thrown_away_after_a_second_try(api, run):
    api.on["summary"] = lambda data, count: {
        "points": [
            {"text": "Real", "segment_ids": ["s2", "s2", "s99"]},
            {"text": "Invented", "segment_ids": ["s99"]},
            {"text": "No source", "segment_ids": []},
            {"text": "", "segment_ids": ["s1"]},
            {"segment_ids": ["s1"]},
        ]
    }
    result = run("summary", {"language": "en", "segments": segments(3)})
    assert result["points"] == [{"text": "Real", "segment_ids": ["db-1"]}]
    assert result["rejected"] == 4 and len(api.purpose_calls("summary")) == 2


def test_nothing_is_kept_when_no_point_has_a_source(api, run):
    api.on["summary"] = lambda data, count: {"points": [{"text": "Invented", "segment_ids": ["db-1"]}]}
    failure = run.fails("summary", {"language": "en", "segments": segments(3)})
    assert failure["code"] == "invalid_citations" and failure["retryable"]


def test_a_better_second_answer_is_used(api, run):
    api.on["extract"] = lambda data, count: {
        "entities": [{"type": "money", "text": "RM5,000", "segment_ids": ["s1" if count == 2 else "s77"]}],
        "gaps": [{"question": "Who paid?", "why": ""}, {"question": "When?", "why": "No date"}],
    }
    result = run("extraction", {"language": "en", "segments": segments(2)})
    assert result["entities"] == [{"type": "money", "text": "RM5,000", "segment_ids": ["db-0"]}]
    assert result["gaps"] == [{"question": "When?", "why": "No date"}]
    assert result["model_call_ids"] == ["extract-2"] and result["rejected"] == 0


def test_very_long_items_are_summarised_in_parts_and_keep_their_citations(api, run):
    api.on["summary"] = lambda data, count: {
        "points": [{"text": f"p{count}", "segment_ids": [data["segments"][0]["id"], data["segments"][-1]["id"]]}]
    }
    result = run("summary", {"language": "en", "segments": segments(50, "x" * 5000 + "{n}")})
    calls = api.purpose_calls("summary")
    assert len(calls) == 4 and calls[-1]["segments"] == [{"id": f"s{n}", "speaker": None, "text": f"p{n}"} for n in (1, 2, 3)]
    assert result["points"] == [{"text": "p4", "segment_ids": ["db-0", "db-22", "db-46", "db-49"]}]


@pytest.mark.parametrize("style", ["qa", "narrative"])
def test_statement_blocks(api, run, style):
    result = run("statement_draft", {"language": "ms", "style": style, "segments": segments(3)})
    assert api.purpose_calls("statement_draft")[0]["style"] == style
    block = result["blocks"][0]
    if style == "qa":
        assert block == {"type": "qa", "question": "What?", "answer": "That.", "segment_ids": ["db-0", "db-1"]}
    else:
        assert block == {"type": "para", "text": "I say so.", "segment_ids": ["db-0"]}


def test_statement_block_without_an_answer_is_rejected(api, run):
    api.on["statement_draft"] = lambda data, count: {
        "blocks": [
            {"type": "qa", "question": "What?", "answer": "", "segment_ids": ["s1"]},
            {"type": "qa", "question": "Who?", "answer": "Ali.", "segment_ids": ["s2"]},
        ]
    }
    result = run("statement_draft", {"language": "en", "style": "qa", "segments": segments(3)})
    assert [b["question"] for b in result["blocks"]] == ["Who?"] and result["rejected"] == 1


def test_an_empty_item_is_refused(api, run):
    assert run.fails("summary", {"language": "en", "segments": [{"id": "a", "text": " "}]})["code"] == "nothing_to_read"
