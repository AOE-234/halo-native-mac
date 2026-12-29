# source env.zsh BUILD: sets AIRCONV_BUILD and LLVM15 for hn-build. BUILD is the main project's build folder.
# The converter is the one of build.zsh (shorter shaders, work/reports/65). Its folder is named after the patch it was
# made with, and says so inside: a changed patch gets a new converter, built here. If that fails, this fails too, and a
# caller with `set -e` stops: until 28 December it went on with the unpatched one, with only a warning (R12-02).
# An AIRCONV_BUILD or LLVM15 that is already set is left as it is. Whoever wants the unpatched one, whose shaders are right
# but longer, sets AIRCONV_BUILD=BUILD/step0-shaders/vendor/airconv-build.
if [[ -z ${AIRCONV_BUILD:-} ]]; then
  () {
    local here=$1 build=$2 patched folder
    patched=$(shasum -a 256 $here/ahead-of-time.patch | cut -d' ' -f1)
    folder=$build/opt-airconv-${patched[1,12]}
    AIRCONV_BUILD=$folder/airconv-build
    if [[ ! -f $folder/patch.sha256 || $(<$folder/patch.sha256) != $patched ||
          ! -f $AIRCONV_BUILD/src/airconv/darwin/libairconv.a ||
          ! -f $AIRCONV_BUILD/libs/DXBCParser/libDXBCParserNative.a ]] &&
      ! zsh $here/build.zsh $build/step0-shaders/vendor $folder >&2; then
      print -u2 "STOPPED: the shader converter of $folder could not be built, see above"
      unset AIRCONV_BUILD
      return 1
    fi
  } ${${(%):-%x}:A:h} $1 || return 1
fi
export AIRCONV_BUILD LLVM15=${LLVM15:-$1/step0-shaders/vendor/llvm}
