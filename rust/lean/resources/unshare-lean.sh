
root=$1
candidate=$2
project_relative=$3
toolchain=$4
toolchain_bin=$5
runtime=$6
counter=$7
axioms=$8
packages=$9
shift 9
overrides=$1
manifest=$2
shift 2
mount --make-rprivate /
ulimit -v 33554432 2>/dev/null || true
ulimit -u 4096 2>/dev/null || true
ulimit -n 4096 2>/dev/null || true
mount --bind /usr "$root/usr"
mount -o remount,bind,ro "$root/usr"
mount --bind "$candidate" "$root/workspace"
mount -t tmpfs -o mode=755,nosuid,noexec tmpfs "$root/dev"
for device in null zero full random urandom; do
  touch "$root/dev/$device"
  mount --bind "/dev/$device" "$root/dev/$device"
done
if [ -n "$packages" ]; then
  cache_target="$root/workspace"
  if [ -n "$project_relative" ]; then cache_target="$cache_target/$project_relative"; fi
  mkdir -p "$cache_target/.lake/packages"
  mount --bind "$packages" "$cache_target/.lake/packages"
  mount -o remount,bind,ro "$cache_target/.lake/packages"
fi
if [ -n "$overrides" ]; then
  override_target="$root/workspace"
  if [ -n "$project_relative" ]; then override_target="$override_target/$project_relative"; fi
  mount --bind "$overrides" "$override_target/.lake/package-overrides.json"
  mount -o remount,bind,ro "$override_target/.lake/package-overrides.json"
fi
if [ -n "$manifest" ]; then
  manifest_target="$root/workspace"
  if [ -n "$project_relative" ]; then manifest_target="$manifest_target/$project_relative"; fi
  mount --bind "$manifest" "$manifest_target/lake-manifest.json"
  mount -o remount,bind,ro "$manifest_target/lake-manifest.json"
fi
if [ -n "$toolchain" ]; then
  mount --bind "$toolchain" "$root/toolchains/elan"
  mount -o remount,bind,ro "$root/toolchains/elan"
fi
if [ -n "$runtime" ]; then
  mkdir -p "$root/runtime/node"
  mount --bind "$runtime" "$root/runtime/node"
  mount -o remount,bind,ro "$root/runtime/node"
fi
mount -t tmpfs -o mode=1777,nosuid,nodev tmpfs "$root/tmp"
mount -t proc -o nosuid,nodev,noexec proc "$root/proc"
if [ -n "$project_relative" ]; then
  sandbox_cwd=/workspace/$project_relative
else
  sandbox_cwd=/workspace
fi
if [ -z "$toolchain_bin" ]; then toolchain_bin=/toolchains/elan/bin; fi
exec chroot "$root" /usr/bin/env -i \
  PATH=/runtime/node:/runtime/node/bin:$toolchain_bin:/usr/local/bin:/usr/bin:/bin \
  HOME=/tmp TMPDIR=/tmp LANG=C.UTF-8 ELAN_HOME=/toolchains/elan LEAN_NUM_THREADS=1 LEAN_STACK_SIZE_KB=8192 \
  DEEPSCIENTIST_TEST_LEAN_COUNTER="$counter" \
  DEEPSCIENTIST_TEST_LEAN_AXIOMS="$axioms" \
  /usr/bin/env --chdir="$sandbox_cwd" "$@"
