#!/bin/bash
# Measure rill check on cost corpus with the guard patch
set -e

RILL="target/prototypes/prefix/bin/rill"
OUTDIR="$1"
MODE="${2:-check}"

mkdir -p "$OUTDIR"

echo "=== Measuring cost corpus with $MODE ==="
echo "Output directory: $OUTDIR"

# Find all .rill files in tests/cost
find tests/cost -name "*.rill" | sort | while read -r file; do
    relpath="${file#tests/cost/}"
    outname=$(echo "$relpath" | tr '/' '_' | sed 's/\.rill$//')
    
    if [ "$MODE" = "check" ]; then
        # Run rill check, capture exit code and output
        set +e
        output=$($RILL check "$file" 2>&1)
        exitcode=$?
        set -e
        
        # Save result
        echo "$exitcode" > "$OUTDIR/$outname.exit"
        echo "$output" > "$OUTDIR/$outname.out"
        
        if [ $exitcode -ne 0 ]; then
            echo "FAIL: $relpath (exit $exitcode)"
        fi
    elif [ "$MODE" = "build" ]; then
        # Run rill build, capture exit code and output
        set +e
        output=$($RILL build "$file" 2>&1)
        exitcode=$?
        set -e
        
        echo "$exitcode" > "$OUTDIR/$outname.exit"
        echo "$output" > "$OUTDIR/$outname.out"
        
        if [ $exitcode -ne 0 ]; then
            echo "FAIL: $relpath (exit $exitcode)"
        fi
    elif [ "$MODE" = "run" ]; then
        # Run rill run, capture exit code and output
        set +e
        output=$($RILL run "$file" 2>&1)
        exitcode=$?
        set -e
        
        echo "$exitcode" > "$OUTDIR/$outname.exit"
        echo "$output" > "$OUTDIR/$outname.out"
        
        if [ $exitcode -ne 0 ]; then
            echo "FAIL: $relpath (exit $exitcode)"
        fi
    fi
done

echo "=== Done ==="
