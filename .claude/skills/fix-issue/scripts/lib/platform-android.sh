# shellcheck shell=bash
# shellcheck disable=SC2034
#
# Steps on the Android platform (the app under android/, over the core's FFI crate). They run on a Mac or on Linux with a
# JDK 21, the Android SDK and the NDK, and always need --platform android:
#   verify.sh [options] build                       # the debug APK, for the kind of phone this computer can emulate
#   verify.sh [options] core [arm64-v8a|x86_64]     # the core for one kind of phone, and its 16 KB pages
#   verify.sh [options] bindings                    # write the Kotlin bindings from the core and compile them
#   verify.sh [options] test [module] [filter]      # the JVM tests of every module, or of app, model or interop
#   verify.sh [options] lint                        # ktlint, Android Lint, and what may not leave :interop
#   verify.sh [options] device [module] [filter]    # the tests that need a phone, on the emulator or phone that is connected
#
# A filter is part of a test's class or method name. Counts come from the JUnit XML this run wrote, never from the console.
# Every step builds the core first, which Cargo keeps in target/.
# JAVA_HOME, ANDROID_HOME, ANDROID_SERIAL and Cargo's variables reach Gradle as set. --offline keeps Gradle and Cargo off
# the network. --no-wait changes nothing: Gradle and Cargo wait for their own locks. --jobs <n> caps Gradle's workers too.

# Sourced by verify.sh, which owns the options, the log and the verdict. STEP_DETAIL is read by emit over there, which is
# all SC2034 is off for.

ANDROID_DIR="$REPO_ROOT/android"
RERUN_SCRIPT="$SCRIPT_DIR/lib/android-rerun.init.gradle.kts"
CARGO_ERROR_PATTERN='^error(\[E[0-9]+\])?: '
# kotlinc and KSP, java itself, aapt, ktlint, Android Lint.
KOTLIN_ERROR_PATTERN='^e: |^Error: |^Exception in thread |^ERROR: ?/|\.kts?:[0-9]+:[0-9]+: .*\([a-z-]+:[a-z-]+\)$|: Error: .*\[[A-Za-z]+( from [^]]*)?\]$'

# ---------------------------------------------------------------------------- environment

inconclusive() {
    STATUS=INCONCLUSIVE
    note "cause: $1. Nothing was run."
    [ -z "${2:-}" ] || note "  $2"
    emit "" 2
}

catalog_version() {
    sed -n "s/^$1 = \"\(.*\)\"\$/\1/p" "$ANDROID_DIR/gradle/libs.versions.toml"
}

load_java() {
    local home major
    if [ -z "${JAVA_HOME:-}" ]; then
        home="${JAVA_HOME_21_X64:-}"
        [ -n "$home" ] || home="$(/usr/libexec/java_home -v 21 2> /dev/null)"
        [ -z "$home" ] || export JAVA_HOME="$home"
    fi
    # macOS has a java command that only says none is installed. An older JDK fails in the compiler, which reads like a
    # defect.
    major="$("${JAVA_HOME:+$JAVA_HOME/bin/}java" -version 2>&1 | sed -n 's/.* version "\([0-9]*\).*/\1/p' | head -1)"
    [ "${major:-0}" -ge 21 ] \
        || inconclusive "no JDK 21 here${major:+, only JDK $major}" "install one, or name it with JAVA_HOME"
}

load_sdk() {
    local candidate ndk
    for candidate in "${ANDROID_HOME:-}" "$HOME/Library/Android/sdk" "$HOME/Android/Sdk"; do
        [ -n "$candidate" ] && [ -d "$candidate" ] || continue
        export ANDROID_HOME="$candidate"
        ndk="$(catalog_version ndk)"
        [ -d "$ANDROID_HOME/ndk/$ndk" ] \
            || inconclusive "$ANDROID_HOME has no NDK $ndk" "sdkmanager --install 'ndk;$ndk'"
        return
    done
    inconclusive "no Android SDK here" "android/CONTRIBUTING.md says what to install"
}

prepare() {
    [ -f "$ANDROID_DIR/settings.gradle.kts" ] \
        || inconclusive "$REPO_ROOT has no android/settings.gradle.kts" "make the tree from a newer main"
    if ! command -v cargo > /dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
        # shellcheck source=/dev/null
        . "$HOME/.cargo/env"
    fi
    require_tool cargo
    require_tool python3
    load_java
    load_sdk
    if is_offline; then
        export CARGO_NET_OFFLINE=true
    fi
}

# Without the build cache, which would answer from what another checkout compiled.
gradle() {
    local options=(--console=plain --no-build-cache --init-script "$RERUN_SCRIPT")
    is_offline && options+=(--offline)
    [ -z "$JOBS" ] || options+=(--max-workers="$JOBS")
    (cd "$ANDROID_DIR" && ./gradlew "${options[@]}" "$@")
}

# Known false failures. Each one presents as a code defect and is not one.
diagnose_environment() {
    local log="$1" found=1
    if grep -q 'No space left on device' "$log" 2> /dev/null; then
        note "cause: the disk is full. The core for a phone and for this computer takes several GB in the Cargo target folder."
        found=0
    fi
    if grep -qE "Unable to update registry|failed to download|failed to fetch|Couldn't resolve host|UnknownHostException|No cached version of .* available for offline mode|Could not (GET|HEAD) 'https" "$log" 2> /dev/null; then
        note "cause: Gradle or Cargo could not download a dependency."
        found=0
    fi
    if grep -qE "the .* target may not be installed|can't find crate for .(core|std)." "$log" 2> /dev/null; then
        note "cause: the pinned Rust toolchain lacks the target. rustup target add aarch64-linux-android x86_64-linux-android"
        found=0
    fi
    if grep -qE 'Failed to install the following (Android )?SDK|failed to find target with hash string|licen[sc]es? have not been accepted' "$log" 2> /dev/null; then
        note "cause: the Android SDK lacks a package the build asks for. android/CONTRIBUTING.md lists them."
        found=0
    fi
    if grep -qE 'JVM garbage collector thrash|OutOfMemoryError' "$log" 2> /dev/null; then
        note "cause: Gradle ran out of memory. Stop other builds and rerun with --jobs 2."
        found=0
    elif grep -q 'Gradle build daemon disappeared' "$log" 2> /dev/null; then
        # Every checkout on the computer shares the daemon, so a gradlew --stop elsewhere ends this build too.
        note "cause: the Gradle daemon went away. Another session stopped it, or the system did for its memory. Run the step again."
        found=0
    fi
    if grep -qE 'device .* not found|device offline|INSTALL_FAILED_INSUFFICIENT_STORAGE|No connected devices' "$log" 2> /dev/null; then
        note "cause: the emulator or phone went away or is full."
        found=0
    fi
    return $found
}

# Gradle prints what a tool wrote and then its own account of it, so the tools' lines are preferred. Cargo prints the
# message on one line and the location on a later "-->" line, which are paired.
report_errors() {
    local log="$1" errors total
    errors="$(
        {
            grep -E "$KOTLIN_ERROR_PATTERN" "$log" 2> /dev/null
            # With warnings as errors, the lines that say what is wrong are warnings.
            grep -q '^e: warnings found and -Werror specified' "$log" 2> /dev/null && grep -E '^w: file:' "$log"
            awk '
                /^error(\[E[0-9]+\])?: / { message = $0; next }
                message != "" && /^ *--> / { sub(/^ *--> /, ""); print $0 ": " message; message = "" }
            ' "$log" 2> /dev/null
        } | sed -e 's/^ *//' -e "s|file://$REPO_ROOT/||" -e "s|$REPO_ROOT/||" | sort -u
    )"
    [ -n "$errors" ] || errors="$(awk '/^\* What went wrong:/ { inside = 1; next } /^\* Try:/ { inside = 0 } inside && NF' "$log" 2> /dev/null)"
    [ -n "$errors" ] || return 0
    echo "errors:"
    printf '%s\n' "$errors" | head -12 | sed 's/^/  /'
    total="$(printf '%s\n' "$errors" | wc -l | tr -d ' ')"
    [ "$total" -gt 12 ] && echo "  … $((total - 12)) more, see the log"
}

# For a step whose verdict is Gradle's own exit code.
report_build() {
    local log="$1" code="$2"
    if [ "$code" -eq 0 ]; then
        STATUS=PASS
        note "$(grep -E '^[0-9]+ actionable tasks?: ' "$log" | tail -1)"
    elif diagnose_environment "$log"; then
        STATUS=INCONCLUSIVE
    else
        STATUS=FAIL
        note "$(report_errors "$log")"
    fi
}

# For a step that runs tests: the reports written since it started, and Gradle's exit code beside them.
report_tests() {
    local log="$1" code="$2" started="$3" filter="$4" counts tallied
    shift 4
    counts="$(python3 "$ANDROID_DIR/ci/junit-cases.py" --newer-than "$started" "$@" 2>&1)"
    tallied=$?
    note "$counts"
    if [ $tallied -eq 1 ]; then
        STATUS=FAIL
    elif [ "$code" -ne 0 ]; then
        if diagnose_environment "$log"; then
            STATUS=INCONCLUSIVE
        else
            STATUS=FAIL
            note "cause: Gradle failed and no test did. The errors below are from the build."
            note "$(report_errors "$log")"
        fi
    elif [ $tallied -ne 0 ]; then
        STATUS=INCONCLUSIVE
        if [ -n "$filter" ]; then
            note "cause: the filter matched no test."
        else
            note "cause: no test ran."
        fi
    else
        STATUS=PASS
    fi
}

# ---------------------------------------------------------------------------- arguments

core_task() {
    case "$1" in
        arm64-v8a) printf ':ffi:buildDebugCoreARM64' ;;
        x86_64) printf ':ffi:buildDebugCoreX86_64' ;;
        *) echo "no such kind of phone: $1 (there are: arm64-v8a, x86_64)" >&2; exit 3 ;;
    esac
}

# An emulator runs the processor of the computer it is on.
host_abi() {
    case "$(uname -m)" in
        arm64 | aarch64) printf 'arm64-v8a' ;;
        *) printf 'x86_64' ;;
    esac
}

# The modules with tests of one kind, which is the name of a folder under src/.
modules_with() {
    local dir names=""
    for dir in "$ANDROID_DIR"/*/src/"$1"; do
        [ -d "$dir" ] || continue
        dir="${dir%/src/"$1"}"
        names="$names ${dir##*/}"
    done
    printf '%s' "${names# }"
}

# Sets MODULES and FILTER from a test step's words. $1 is the folder under src/ that holds the tests.
read_test_words() {
    local kind="$1" named="${2:-}"
    shift
    MODULES="$(modules_with "$kind")"
    if [ -n "$named" ] && [ -f "$ANDROID_DIR/$named/build.gradle.kts" ]; then
        case " $MODULES " in
            *" $named "*) MODULES="$named"; shift ;;
            *) echo "$named has no $kind folder (with one: $MODULES)" >&2; exit 3 ;;
        esac
    fi
    [ $# -le 1 ] || { echo "one filter at a time: $*" >&2; exit 3; }
    FILTER="${1:-}"
    [ -n "$MODULES" ] || inconclusive "no module has a src/$kind folder"
    STEP_DETAIL="$MODULES${FILTER:+, filter $FILTER}"
}

connected_devices() {
    local adb="$ANDROID_HOME/platform-tools/adb" serial
    [ -x "$adb" ] || return 0
    "$adb" devices 2> /dev/null | awk '$2 == "device" { print $1 }' | while read -r serial; do
        [ -z "${ANDROID_SERIAL:-}" ] || [ "$ANDROID_SERIAL" = "$serial" ] || continue
        printf '%s %s\n' "$serial" "$("$adb" -s "$serial" shell getprop ro.product.cpu.abi < /dev/null | tr -d '\r')"
    done
}

# ---------------------------------------------------------------------------- steps

platform_parse() {
    local log="$1"
    case "$(basename "$log")" in
        test-* | device-*)
            STATUS=INCONCLUSIVE
            note "cause: the counts were in the XML reports, which a later run replaces. Run the step again."
            ;;
        *) report_build "$log" "$(grep -q '^BUILD SUCCESSFUL' "$log" && echo 0 || echo 1)" ;;
    esac
}

platform_step() {
    local log code abi task module started
    local tasks=() folders=()
    case "$STEP" in
        build)
            prepare
            abi="$(host_abi)"
            STEP_DETAIL="debug APK, $abi"
            log="$(new_log build)"
            gradle :app:assembleDebug "-Ptablepro.abis=$abi" > "$log" 2>&1
            code=$?
            report_build "$log" $code
            [ "$STATUS" != PASS ] || note "app: $(find "$ANDROID_DIR/app/build/outputs/apk/debug" -name '*.apk' | head -1)"
            emit "$log" $code
            ;;

        core)
            abi="${1:-arm64-v8a}"
            task="$(core_task "$abi")" || exit $?
            STEP_DETAIL="$abi"
            prepare
            log="$(new_log "core-$abi")"
            gradle "$task" "-Ptablepro.abis=$abi" > "$log" 2>&1
            code=$?
            if [ $code -eq 0 ]; then
                python3 "$ANDROID_DIR/ci/check-page-size.py" "$ANDROID_DIR/ffi/build/generated/jniLibs/${task#:ffi:}" >> "$log" 2>&1
                code=$?
                [ $code -eq 0 ] || note "$(grep '^::error' "$log" | sed "s|$REPO_ROOT/||")"
            fi
            report_build "$log" $code
            emit "$log" $code
            ;;

        bindings)
            STEP_DETAIL=":ffi"
            prepare
            log="$(new_log bindings)"
            gradle :ffi:compileDebugKotlin > "$log" 2>&1
            code=$?
            report_build "$log" $code
            emit "$log" $code
            ;;

        test)
            prepare
            read_test_words test "$@"
            for module in $MODULES; do
                tasks+=(":$module:testDebugUnitTest")
                [ -z "$FILTER" ] || tasks+=(--tests "*$FILTER*")
                folders+=("$ANDROID_DIR/$module/build/test-results/testDebugUnitTest")
            done
            log="$(new_log test)"
            started="$(mktemp)"
            gradle "${tasks[@]}" --continue > "$log" 2>&1
            code=$?
            report_tests "$log" $code "$started" "$FILTER" "${folders[@]}"
            rm -f "$started"
            emit "$log" $code
            ;;

        lint)
            STEP_DETAIL="ktlint, Android Lint and the core boundary"
            prepare
            log="$(new_log lint)"
            gradle ktlintCheck lintDebug checkCoreBoundary "-Ptablepro.abis=$(host_abi)" --continue > "$log" 2>&1
            code=$?
            report_build "$log" $code
            emit "$log" $code
            ;;

        device)
            prepare
            read_test_words androidTest "$@"
            local devices
            devices="$(connected_devices)"
            [ -n "$devices" ] \
                || inconclusive "no emulator or phone is connected${ANDROID_SERIAL:+ as $ANDROID_SERIAL}" "start one: android/CONTRIBUTING.md"
            note "on: $(printf '%s\n' "$devices" | paste -sd, - | sed 's/,/, /g')"
            for module in $MODULES; do
                tasks+=(":$module:connectedDebugAndroidTest")
                folders+=("$ANDROID_DIR/$module/build/outputs/androidTest-results/connected")
            done
            [ -z "$FILTER" ] || tasks+=("-Pandroid.testInstrumentationRunnerArguments.tests_regex=.*$FILTER.*")
            tasks+=("-Ptablepro.abis=$(printf '%s\n' "$devices" | awk '{ print $2 }' | sort -u | paste -sd, -)")
            log="$(new_log device)"
            started="$(mktemp)"
            gradle "${tasks[@]}" --continue > "$log" 2>&1
            code=$?
            report_tests "$log" $code "$started" "$FILTER" "${folders[@]}"
            rm -f "$started"
            emit "$log" $code
            ;;

        *)
            echo "unknown step: $STEP" >&2
            usage
            ;;
    esac
}
