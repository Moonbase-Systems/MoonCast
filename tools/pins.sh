# Pinned downloads, copied from moonbase-bridge (crates/bridge-modules/src/catalog.rs on `dev`).
# ONNX Runtime 1.31.0 (Microsoft, MIT) and UltraFace RFB-320 (Linzaer, MIT).
# A file is: <sha256> <size> <name>.

ORT_RELEASE=https://github.com/microsoft/onnxruntime/releases/download/v1.31.0
MODEL_COMMIT=https://raw.githubusercontent.com/Linzaer/Ultra-Light-Fast-Generic-Face-Detector-1MB/dffdddda9794a50607cba8f318507a28c1c27cab

MODEL_URL=$MODEL_COMMIT/models/onnx/version-RFB-320.onnx
MODEL_PIN="34cd7e60aeff28744c657de7a3dc64e872d506741de66987f3426f2b79f88017 1270727 version-RFB-320.onnx"
MODEL_LICENSE_URL=$MODEL_COMMIT/LICENSE
MODEL_LICENSE_PIN="21f0df2b54c9fef1b4f4061dd0b153bc72f071b5ce9fc04234f13ebfd093b44c 1063 ultraface-LICENSE.txt"

# For each system: the archive, then what is taken out of it as <sha256> <size> <name> <entry>.
WINDOWS_ARCHIVE_PIN="3958d8a44984160692c1b4ffd0de3cb48f8c39f9d34bb31e433db06e30b82195 82887349 onnxruntime-win-x64-1.31.0.zip"
WINDOWS_FILES="
0c42dc4e278f0968fdf9ebf1b1e54a74c657a9942e70803e453c91993451cf4c 17253176 onnxruntime.dll lib/onnxruntime.dll
c250d6278f0b47a6439fb7592b08b58a55eb9f535aa49a1db63211c3f982b674 1094 onnxruntime-LICENSE.txt LICENSE
c53a76501ef60db6f865f20599f220761201ac4057683acefdab37d861b86622 344457 onnxruntime-ThirdPartyNotices.txt ThirdPartyNotices.txt
"
LINUX_ARCHIVE_PIN="cc5c72baf5ae5c8238a6841f0897227be2d02826b9cf98eaf02fdefaeeb03a57 11408003 onnxruntime-linux-x64-1.31.0.tgz"
LINUX_FILES="
469849977cb60744ea160927e1a3a0643fd4c55c0aff743251c6d293402e334e 29345384 libonnxruntime.so.1.31.0 lib/libonnxruntime.so.1.31.0
2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c 1073 onnxruntime-LICENSE.txt LICENSE
143764b952fdb1a7c69ce653bfba74a7744d6a8a573bfb73e235fba356c83de3 338088 onnxruntime-ThirdPartyNotices.txt ThirdPartyNotices.txt
"
