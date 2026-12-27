#!/bin/bash
# The compiler's answer for one repository, from a container thrown away after.
#
#     run.sh <copy of a repository> <truth.tsv> <project or solution inside it>...
#
# Packages are restored first, with the network; the repository's own build
# files are then evaluated without it.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); repo=$(realpath "$1"); out=$2; shift 2
name=sci-oracle-csharp-$$
trap 'docker rm -f $name >/dev/null' EXIT
docker run -d --name $name --memory 3g --cpus 2 --pids-limit 800 --security-opt no-new-privileges \
  -e DOTNET_CLI_TELEMETRY_OPTOUT=1 -e DOTNET_NOLOGO=1 -e MSBUILDDISABLENODEREUSE=1 -e ContinuousIntegrationBuild=false \
  mcr.microsoft.com/dotnet/sdk:10.0 sleep infinity >/dev/null
docker cp -q "$here" $name:/oracle
docker cp -q "$repo" $name:/repo
docker exec $name dotnet build -c Release -o /tool /oracle/oracle.csproj -v q -p:EnableWindowsTargeting=true >&2
for project in "$@"; do
  docker exec -w /repo $name dotnet restore "$project" -v q -p:EnableWindowsTargeting=true -p:NuGetAudit=false >&2 || true
done
docker network disconnect bridge $name
docker exec -w /repo -e EnableWindowsTargeting=true $name dotnet /tool/oracle.dll /repo "$@" > "$out"
wc -l "$out" >&2
