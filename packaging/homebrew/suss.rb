# Homebrew formula template for Suss (update version and sha256 values per release tag).
class Suss < Formula
  desc "Idiomatic Clojure compiled to WebAssembly GC and WASI 0.3.1"
  homepage "https://github.com/bobby/suss"
  version "0.1.0-alpha"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/bobby/suss/releases/download/v#{version}/suss-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_MACOS_ARM64_SHA256"
    end
  end

  on_linux do
    if Hardware::CPU.intel?
      url "https://github.com/bobby/suss/releases/download/v#{version}/suss-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_LINUX_X86_64_SHA256"
    elsif Hardware::CPU.arm?
      url "https://github.com/bobby/suss/releases/download/v#{version}/suss-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_LINUX_ARM64_SHA256"
    end
  end

  def install
    bin.install "suss"
  end

  def caveats
    <<~EOS
      Run `suss doctor` to verify WASI 0.3.1 host support.
      For `suss compile --optimize`, install Binaryen 133+:
        brew install binaryen
    EOS
  end

  test do
    assert_equal "6", shell_output("#{bin}/suss -e '(+ 1 2 3)'").strip
  end
end
