# The AUv2 build of the Drum Spike ARA plugin (#787): the CLAP wrapped by clap-wrapper 0.18.0.
# check.sh build runs this project (not the top-level project of the wrapper, whose AUv2 target
# has fixed example codes). The ARA tag of the AudioComponents entry comes from the build helper
# of the wrapper: the CLAP has the features ara:supported and ara:required.
#
#   -DDS_CLAP_WRAPPER_DIR=<clap-wrapper>   -DDS_EMBEDDED_CLAP=<the CLAP bundle to embed>
#   -DAUDIOUNIT_SDK_ROOT=<AudioUnitSDK>    -DDS_AU_VERSION=<version>
cmake_minimum_required(VERSION 3.21)
project(drumspike_ara_au LANGUAGES C CXX OBJC OBJCXX)
if(NOT DEFINED CMAKE_CXX_STANDARD)
  set(CMAKE_CXX_STANDARD 17)
endif()
add_subdirectory(${DS_CLAP_WRAPPER_DIR} clap-wrapper)

# The component codes: type aufx (an audio effect: the CLAP says audio-effect), the manufacturer
# code has an upper case letter (Apple keeps all-lower-case codes), the subtype names the plugin.
set(DS_AU_TYPE "aufx")
set(DS_AU_SUBTYPE "DsAr")
set(DS_AU_MANUFACTURER "CBVl")

add_library(DrumSpikeAra_as_auv2 MODULE)
target_add_auv2_wrapper(
  TARGET DrumSpikeAra_as_auv2
  OUTPUT_NAME "DrumSpikeAra"
  BUNDLE_IDENTIFIER "com.cherryblossomvalley.drumspike.ara.au"
  BUNDLE_VERSION "${DS_AU_VERSION}"
  INSTRUMENT_TYPE "${DS_AU_TYPE}"
  SUBTYPE_CODE "${DS_AU_SUBTYPE}"
  MANUFACTURER_CODE "${DS_AU_MANUFACTURER}"
  MANUFACTURER_NAME "Cherry Blossom Valley"
  MACOS_EMBEDDED_CLAP_LOCATION "${DS_EMBEDDED_CLAP}"
)
