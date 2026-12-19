import copy
import json
import tempfile
import unittest
from pathlib import Path

import validate_report_jsonl as validator

SCHEMA = validator.load_schema(validator.SCHEMA_PATH)
URI = "file:///work/app/main.rill"


def location():
    return {
        "uri": URI,
        "sourceSnapshotId": "fnv1a64-0123456789abcdef",
        "startByte": "7",
        "endByte": "11",
        "start": {"line": "1", "column": "8"},
        "end": {"line": "1", "column": "12"},
    }


def record(sequence, kind, **body):
    return {
        "schemaVersion": 1,
        "runId": "run-1",
        "sequence": str(sequence),
        "kind": kind,
        "context": None,
        **body,
    }


def expectation():
    return record(
        1,
        "expectationResult",
        expectation={
            "id": f"{URI}#7-11",
            "location": location(),
            "expression": "true",
            "status": "passed",
            "observations": [],
            "previewBudget": {"maxDepth": "4", "maxChildren": "8", "maxRenderedBytes": "4096"},
            "previewIncomplete": False,
        },
    )


def summary():
    return record(
        2,
        "summary",
        summary={
            "operation": "test",
            "phase": "expectations",
            "outcome": "passed",
            "analysisComplete": True,
            "reportComplete": True,
            "countsExact": True,
            "counts": {
                "errors": "0",
                "warnings": "0",
                "expectationsDiscovered": "1",
                "expectationsEvaluated": "1",
                "expectationsPassed": "1",
                "expectationsFailed": "0",
                "omittedPrimaryReports": "0",
            },
        },
    )


def diagnostic():
    return record(
        1,
        "diagnostic",
        diagnostic={
            "code": "R0001",
            "severity": "error",
            "message": "a message",
            "primary": {"location": location(), "label": "here"},
            "related": [],
            "notes": [],
            "help": [],
            "suggestions": [],
        },
    )


def tool_failure():
    return record(
        1,
        "toolFailure",
        failure={"code": "R9000", "message": "broke", "phase": "driver", "analysisTrusted": False},
    )


def lines(*records):
    return [json.dumps(item) for item in records]


class AcceptedRecordTests(unittest.TestCase):
    def test_a_record_of_every_kind_is_accepted(self):
        for name, build in [
            ("expectationResult", expectation),
            ("summary", summary),
            ("diagnostic", diagnostic),
            ("toolFailure", tool_failure),
        ]:
            with self.subTest(kind=name):
                self.assertEqual(validator.problems(lines(build()), SCHEMA), [])

    def test_an_optional_field_the_schema_declares_is_accepted(self):
        item = summary()
        item["summary"]["firstUnrecorded"] = {
            "id": f"{URI}#7-11",
            "location": location(),
            "expression": "true",
        }
        self.assertEqual(validator.problems(lines(item), SCHEMA), [])

    def test_a_free_form_object_the_schema_leaves_open_accepts_any_key(self):
        item = diagnostic()
        item["context"] = {"id": "c", "snapshotId": "s", "compilerOptions": {"anything": 1}}
        self.assertEqual(validator.problems(lines(item), SCHEMA), [])

    def test_a_report_with_no_record_is_accepted(self):
        self.assertEqual(validator.problems([], SCHEMA), [])


class RefusedRecordTests(unittest.TestCase):
    def refused(self, item, schema=SCHEMA):
        found = validator.problems(lines(item), schema)
        self.assertEqual(len(found), 1, found)
        return found[0]

    def test_an_unknown_field_on_the_record_is_refused_and_named(self):
        item = summary()
        item["surprise"] = True
        self.assertIn("surprise", self.refused(item))

    def test_an_unknown_field_inside_a_nested_object_is_refused_and_named(self):
        for build, path in [
            (expectation, ("expectation", "location")),
            (expectation, ("expectation", "previewBudget")),
            (summary, ("summary", "counts")),
            (summary, ("summary",)),
            (diagnostic, ("diagnostic", "primary", "location", "start")),
            (tool_failure, ("failure",)),
        ]:
            with self.subTest(path=path):
                item = build()
                node = item
                for key in path:
                    node = node[key]
                node["surprise"] = "x"
                self.assertIn("surprise", self.refused(item))

    def test_a_field_removed_from_a_copy_of_the_schema_is_refused(self):
        item = summary()
        item["summary"]["firstUnrecorded"] = {
            "id": f"{URI}#7-11",
            "location": location(),
            "expression": "true",
        }
        reduced = copy.deepcopy(SCHEMA)
        del reduced["$defs"]["summaryRecord"]["allOf"][1]["properties"]["summary"]["properties"][
            "firstUnrecorded"
        ]
        self.assertEqual(validator.problems(lines(item), SCHEMA), [])
        self.assertIn("firstUnrecorded", self.refused(item, reduced))

    def test_a_value_the_schema_constrains_is_still_refused(self):
        item = summary()
        item["sequence"] = 2
        self.assertIn("sequence", self.refused(item))

    def test_a_uri_that_is_not_a_uri_is_refused(self):
        item = expectation()
        item["expectation"]["location"]["uri"] = "/work/main #1é.rill"
        self.assertIn("uri", self.refused(item))

    def test_the_message_names_the_line_of_the_failing_record(self):
        bad = summary()
        bad["surprise"] = True
        found = validator.problems(lines(expectation(), bad), SCHEMA)
        self.assertEqual(len(found), 1, found)
        self.assertTrue(found[0].startswith("line 2: "), found)

    def test_a_line_that_is_not_json_is_refused(self):
        found = validator.problems(["{not json"], SCHEMA)
        self.assertEqual(len(found), 1, found)
        self.assertTrue(found[0].startswith("line 1: not JSON"), found)


class SchemaStaysOpenTests(unittest.TestCase):
    def test_the_published_schema_itself_still_allows_unknown_fields(self):
        item = summary()
        item["surprise"] = True
        validator.Draft202012Validator(SCHEMA).validate(item)


class CommandLineTests(unittest.TestCase):
    def run_main(self, *arguments):
        from contextlib import redirect_stderr
        import io

        error = io.StringIO()
        with redirect_stderr(error):
            status = validator.main(list(arguments))
        return status, error.getvalue()

    def write(self, directory, name, records):
        path = Path(directory) / name
        path.write_text("\n".join(lines(*records)) + "\n", encoding="utf-8")
        return str(path)

    def test_a_valid_file_exits_0(self):
        with tempfile.TemporaryDirectory() as directory:
            good = self.write(directory, "good.jsonl", [expectation(), summary()])
            self.assertEqual(self.run_main(good), (0, ""))

    def test_an_empty_file_exits_0(self):
        with tempfile.TemporaryDirectory() as directory:
            empty = Path(directory) / "empty.jsonl"
            empty.write_text("", encoding="utf-8")
            self.assertEqual(self.run_main(str(empty)), (0, ""))

    def test_a_non_empty_file_whose_last_record_is_not_a_summary_exits_1_and_names_that_line(self):
        with tempfile.TemporaryDirectory() as directory:
            for name, records, last in (
                ("only.jsonl", [expectation()], 1),
                ("early.jsonl", [summary(), expectation()], 2),
                ("failure.jsonl", [tool_failure()], 1),
            ):
                with self.subTest(name=name):
                    path = self.write(directory, name, records)
                    status, message = self.run_main(path)
                    self.assertEqual(status, 1)
                    self.assertEqual(message, f"{path}:{last}: the last record is not a summary\n")

    def test_a_file_that_ends_in_a_summary_is_accepted_whatever_comes_before(self):
        with tempfile.TemporaryDirectory() as directory:
            path = self.write(directory, "refused.jsonl", [diagnostic(), diagnostic(), summary()])
            self.assertEqual(self.run_main(path), (0, ""))

    def test_a_last_line_that_is_not_json_is_named_once(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "cut.jsonl"
            path.write_text(json.dumps(summary()) + "\n{not json\n", encoding="utf-8")
            status, message = self.run_main(str(path))
        self.assertEqual(status, 1)
        self.assertEqual(message.count(f"{path}:2:"), 1, message)

    def test_an_invalid_file_exits_1_and_names_the_file_line_and_field(self):
        with tempfile.TemporaryDirectory() as directory:
            bad = summary()
            bad["surprise"] = True
            path = self.write(directory, "bad.jsonl", [expectation(), bad])
            status, message = self.run_main(path)
        self.assertEqual(status, 1)
        self.assertIn(f"{path}:2:", message)
        self.assertIn("surprise", message)

    def test_a_file_that_does_not_exist_exits_1(self):
        status, message = self.run_main("/nonexistent/report.jsonl")
        self.assertEqual(status, 1)
        self.assertIn("/nonexistent/report.jsonl", message)

    def test_every_file_is_checked_and_one_bad_file_fails_the_run(self):
        with tempfile.TemporaryDirectory() as directory:
            good = self.write(directory, "good.jsonl", [summary()])
            bad = summary()
            bad["surprise"] = True
            wrong = self.write(directory, "wrong.jsonl", [bad])
            status, message = self.run_main(good, wrong)
        self.assertEqual(status, 1)
        self.assertIn("wrong.jsonl:1:", message)

    def test_a_schema_file_can_be_named(self):
        with tempfile.TemporaryDirectory() as directory:
            reduced = copy.deepcopy(SCHEMA)
            del reduced["$defs"]["base"]["properties"]["runId"]
            schema = Path(directory) / "schema.json"
            schema.write_text(json.dumps(reduced), encoding="utf-8")
            report = self.write(directory, "report.jsonl", [summary()])
            status, message = self.run_main("--schema", str(schema), report)
        self.assertEqual(status, 1)
        self.assertIn("runId", message)


if __name__ == "__main__":
    unittest.main()
