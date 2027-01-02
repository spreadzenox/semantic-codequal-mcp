# How each repository installs and tries itself.
recipe() {
  system= later=
  vit='npm ci --no-audit --no-fund'
  case $1 in
  ansilume/*) image=composer:2 later=php:8.3-cli install='composer install --no-interaction --ignore-platform-reqs' try='php vendor/bin/phpunit --testsuite Unit' sum='^ *(OK|Tests:|ERRORS|FAILURES)' ;;
  */claude-agent-team) image=python:3.12 install='python -m venv /h/v && /h/v/bin/pip -q install pytest pyyaml' try='/h/v/bin/python -m pytest -q tests' sum='passed|failed|error' ;;
  */beetsGUI) image=python:3.12 install='python -m venv /h/v && /h/v/bin/pip -q install pytest flask beets==2.12.0 mediafile' try='/h/v/bin/python -m pytest -q' sum='passed|failed' ;;
  */eros-engine) image=rust:1 install='rustup default stable; cargo test --workspace --no-run' try='cargo test --offline --workspace --no-fail-fast' sum='^test result' ;;
  */Wake) image=rust:1 install='rustup default stable; cargo test -p wake-core --no-run' try='cargo test --offline -p wake-core --no-fail-fast' sum='^test result' ;;
  ForgeHubProject/*) image=node:22 install="$vit" try='npm test -w @forgehub/api; npm test -w @forgehub/web' sum='Tests |Test Files ' ;;
  */lastGLANCE) image=node:22 install="$vit" try='npm test' sum='Tests |Test Files ' ;;
  */freellmapi) image=node:22 install="$vit" try='npm test -w server; npm test -w cli; npm test -w client --if-present' sum='Tests |Test Files ' ;;
  */artex-global) image=golang:1.26 install='go mod download && go test -count=1 -run XXX ./...' try='GOFLAGS=-mod=mod GOPROXY=off go test ./...' sum='^(ok|FAIL|---)' ;;
  */autoupdate) image=golang:1.26 install='go mod download && go test -tags unit -run XXX ./...' try='GOPROXY=off go test -tags unit ./...' sum='^(ok|FAIL|---)' ;;
  */blip) image=oven/bun:1.3 install='true' try='bun test' sum='^ *[0-9]+ (pass|fail|skip)' ;;
  */waybeam) image=gcc:13 install='true' try='make test' sum='pass|PASS|fail|FAIL|OK' ;;
  */dobase) image=ruby:3.4.9 system=libvips-dev install='bundle install -j2 && RAILS_ENV=test bin/rails db:prepare' try='RAILS_ENV=test bin/rails test' sum='runs,|tests,' ;;
  */RackPeek) image=mcr.microsoft.com/dotnet/sdk:10.0 install='dotnet build Tests/Tests.csproj' try='dotnet test --no-build Tests/Tests.csproj' sum='Passed!|Failed!|Total' ;;
  */WinProvision-Store) image=mcr.microsoft.com/dotnet/sdk:10.0 install='rm global.json; for p in tests/*/*.csproj; do dotnet build $p; done; true' try='for p in tests/*/*.csproj; do dotnet test --no-build $p; done' sum='Passed!|Failed!' ;;
  */puls) image=composer:2 install='composer install --no-interaction --ignore-platform-reqs' try='php vendor/bin/pest' sum='^ *(OK|Tests:|ERRORS|FAILURES)' ;;
  esac
}
