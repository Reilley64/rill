// The test program and the driver as two regions, in full detail. The fault
// configs and the as-written configs use this view, so that each step of a
// rule-breaking path shows in the report.
import { driverState, programState, step as label, type Vars } from "./labels.ts";

export const title = "One rill test run: the test program and the driver";

export const state = (v: Vars) => ({ "Test program": programState(v), Driver: driverState(v) });

export const step = label;
