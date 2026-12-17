# Shared settings of the kvm-*.sh scripts: the Linux test machine with KVM.
# Override with HOSTEL_KVM_HOST=user@host.
KVM_HOST="${HOSTEL_KVM_HOST:-compresso@minix1}"
# The repository copy on that machine (synced by kvm-sync.sh)
KVM_REPO="hostel"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(dirname "$SCRIPT_DIR")"
