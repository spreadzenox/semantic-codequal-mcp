#!/usr/bin/env python3
"""Declarations of the .NET libraries, for the C# resolver.

    packs/csharp.py [DEST] [--only WORD]    # default: target/declarations/csharp

A .NET assembly describes itself: its metadata (ECMA-335) lists every type and
every signature. This reads them from the reference assemblies that Microsoft
publishes for compilers, and from the assemblies of common packages, and writes
them back as C# files without bodies, one per assembly:

    DEST/std/…     the shared frameworks (Microsoft.NETCore.App.Ref and others)
    DEST/packages/<package>/…

Everything comes from https://api.nuget.org/v3-flatcontainer/<id>/<version>/.
A package is kept only when its own licence field names one of LICENCES; the
versions, licences and addresses are written to DEST/SOURCES.tsv.
"""
import argparse
import io
import re
import shutil
import struct
import urllib.request
import zipfile
from pathlib import Path

NUGET = "https://api.nuget.org/v3-flatcontainer/{0}/{1}/{0}.{1}.nupkg"
LICENCES = {"MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "PostgreSQL"}

# The standard library: what a project gets without asking for a package.
STD = {
    10: ("Microsoft.NETCore.App.Ref/10.0.0", "Microsoft.AspNetCore.App.Ref/10.0.0", "Microsoft.WindowsDesktop.App.Ref/10.0.0"),
    8: ("Microsoft.NETCore.App.Ref/8.0.0", "Microsoft.AspNetCore.App.Ref/8.0.0", "Microsoft.WindowsDesktop.App.Ref/8.0.0"),
}
# Framework libraries shipped as packages.
EXTENSIONS = """
System.Management/10.0.0 System.Configuration.ConfigurationManager/10.0.0 System.ServiceProcess.ServiceController/10.0.0
System.CodeDom/10.0.0 System.DirectoryServices/10.0.0 System.IO.Ports/10.0.0
System.IO.Hashing/10.0.0 System.Runtime.Caching/10.0.0 System.ServiceModel.Primitives/8.0.0
Microsoft.Win32.Registry.AccessControl/10.0.0
""".split()
# Packages that repositories use most, when their licence allows it.
PACKAGES = """
Npgsql/10.0.3 Npgsql.EntityFrameworkCore.PostgreSQL/10.0.3 Newtonsoft.Json/13.0.4 Dapper/2.1.100 Moq/4.21.0 NSubstitute/6.2.0 NUnit/5.0.0 xunit.assert/2.9.3 xunit.core/2.9.3
xunit.abstractions/2.0.3 MSTest.TestFramework/4.5.3 Shouldly/4.3.0 TUnit.Core/1.95.10 TUnit.Assertions/1.95.10
TUnit.Mocks/1.95.10 BenchmarkDotNet/0.15.8 BenchmarkDotNet.Annotations/0.15.8 Castle.Core/5.2.1
Serilog/4.4.2 Serilog.AspNetCore/11.0.1 NLog/6.2.2 log4net/3.6.0 Polly/8.9.1 Polly.Core/8.9.1 FluentValidation/12.2.0
CsvHelper/34.1.0 HtmlAgilityPack/1.13.2 Humanizer.Core/3.0.10 YamlDotNet/18.1.2 Autofac/9.3.5 Quartz/4.10.1
Spectre.Console/0.57.2 Spectre.Console.Cli/0.57.2 System.CommandLine/3.0.1 McMaster.Extensions.CommandLineUtils/5.1.0 Scrutor/7.0.0 Mapster/10.0.16 Microsoft.EntityFrameworkCore/10.0.0
Microsoft.EntityFrameworkCore.Abstractions/10.0.0 Microsoft.EntityFrameworkCore.Relational/10.0.0
Microsoft.EntityFrameworkCore.Sqlite.Core/10.0.0 Microsoft.EntityFrameworkCore.SqlServer/10.0.0
Microsoft.EntityFrameworkCore.InMemory/10.0.0 Microsoft.EntityFrameworkCore.Design/10.0.0
Pomelo.EntityFrameworkCore.MySql/9.0.0 Microsoft.Data.SqlClient/8.0.0 Microsoft.Data.Sqlite.Core/10.0.0
System.Data.SqlClient/4.9.1 MySqlConnector/3.0.0 MongoDB.Driver/3.14.2 MongoDB.Bson/3.14.2 StackExchange.Redis/3.6.0
RabbitMQ.Client/7.3.1 Confluent.Kafka/2.16.0 AWSSDK.Core/4.1.100.3 AWSSDK.S3/4.1.100.2 AWSSDK.SQS/4.1.100.1
AWSSDK.SimpleNotificationService/4.1.100.1 Azure.Core/1.65.1 Azure.Storage.Blobs/12.30.2 Azure.Identity/1.21.0
Azure.Messaging.ServiceBus/7.21.0 NATS.Client.Core/3.4.1 NATS.Client.JetStream/3.4.1 NATS.Net/3.4.1
KubernetesClient/21.0.41 Consul/1.8.0 Pulsar.Client/3.22.0 Swashbuckle.AspNetCore.SwaggerGen/11.0.1
Swashbuckle.AspNetCore.Swagger/11.0.1 Swashbuckle.AspNetCore.SwaggerUI/11.0.1 Microsoft.OpenApi/3.11.1
Microsoft.AspNetCore.Authentication.JwtBearer/10.0.0 Microsoft.AspNetCore.Authentication.OpenIdConnect/10.0.0
Microsoft.AspNetCore.OpenApi/10.0.0 Microsoft.AspNetCore.Mvc.Testing/10.0.0 Microsoft.AspNetCore.TestHost/10.0.0
Microsoft.AspNetCore.Mvc.NewtonsoftJson/10.0.0 Microsoft.AspNetCore.Identity.EntityFrameworkCore/10.0.0
Microsoft.IdentityModel.Tokens/8.26.0 Microsoft.IdentityModel.JsonWebTokens/8.26.0
System.IdentityModel.Tokens.Jwt/8.26.0 Microsoft.Extensions.Http.Polly/10.0.0
Microsoft.Extensions.Hosting.WindowsServices/10.0.0 Microsoft.Extensions.TimeProvider.Testing/10.0.0
Microsoft.Extensions.Hosting.Systemd/10.0.0 Avalonia/12.2.2 Avalonia.Desktop/12.2.2 Avalonia.Headless/12.2.2
Avalonia.Themes.Fluent/12.2.2 Avalonia.Controls.DataGrid/12.1.2 Avalonia.Diagnostics/11.3.24 FluentAvaloniaUI/3.1.0
CommunityToolkit.Mvvm/8.4.2 CommunityToolkit.HighPerformance/8.4.2 CommunityToolkit.Diagnostics/8.4.2
ReactiveUI/28.1.0 Splat/23.1.0 DynamicData/9.5.0 System.Reactive/7.0.0 MahApps.Metro/3.0.0
MaterialDesignThemes/5.4.0 Hardcodet.NotifyIcon.Wpf/2.0.1 GodotSharp/4.8.0 GodotSharpEditor/4.8.0
Google.Protobuf/3.37.1 Grpc.Core.Api/2.85.0 Grpc.Net.Client/2.85.0 Grpc.AspNetCore.Server/2.85.0
MessagePack.Annotations/4.1.2 MessagePack/4.1.2 protobuf-net.Core/3.4.68 ProtoBuf-net/3.4.68 SharpCompress/1.0.0
SharpZipLib/1.4.2 SkiaSharp/4.159.0 Magick.NET-Q16-AnyCPU/15.1.2 Magick.NET.Core/15.1.2 NAudio.Core/3.4.0
SharpHook/8.0.3 Microsoft.CodeAnalysis.Common/5.13.0 Microsoft.CodeAnalysis.CSharp/5.13.0
Microsoft.CodeAnalysis.Workspaces.Common/5.13.0 Microsoft.Build.Framework/18.13.1
Microsoft.Build.Utilities.Core/18.13.1 NuGet.Versioning/8.0.1 NuGet.Protocol/8.0.1 Mono.Cecil/0.11.6 HarmonyX/2.16.1
Lib.Harmony/2.4.3 MonoMod.RuntimeDetour/25.3.6 System.Management.Automation/7.7.1
Microsoft.Management.Infrastructure/4.0.0 OpenTelemetry/1.22.0 OpenTelemetry.Api/1.22.0
OpenTelemetry.Extensions.Hosting/1.22.0 OpenTelemetry.Exporter.OpenTelemetryProtocol/1.22.0 MimeKit/5.2.0
MailKit/5.2.0 SSH.NET/2026.0.1 LibGit2Sharp/0.32.0 RestSharp/114.1.0 Refit/18.2.1 Flurl/4.0.0 Flurl.Http/4.0.2
Octokit/14.0.0 Discord.Net.Core/3.20.2 Discord.Net.WebSocket/3.20.2 Discord.Net.Commands/3.20.2 Telegram.Bot/22.10.5.2
Hangfire.Core/1.8.25 Hangfire.AspNetCore/1.8.25 MassTransit/8.5.2 MassTransit.Abstractions/8.5.2
LiteDB/5.0.21 FluentAssertions/7.2.0 MediatR/12.5.0
MediatR.Contracts/2.0.1 AutoMapper/13.0.1 ClosedXML/0.105.1 OneOf/3.0.271 Nito.AsyncEx.Coordination/5.1.2 NodaTime/3.3.7
TimeZoneConverter/8.0.1 Ardalis.GuardClauses/6.0.0 Microsoft.Orleans.Core.Abstractions/10.4.2
UniTask/2.5.12 FlubuCore/10.1.0 Vanara.Core/5.0.8 Vanara.PInvoke.User32/5.0.8 Vanara.PInvoke.Kernel32/5.0.8
PInvoke.User32/0.7.124 OpenTK.Core/4.9.4 Silk.NET.Core/2.23.0 Veldrid/4.9.0 Blazored.LocalStorage/4.5.0 MudBlazor/9.17.0
Microsoft.AspNetCore.Components.WebAssembly/10.0.0 Microsoft.JSInterop.WebAssembly/10.0.0
Microsoft.Maui.Controls.Core/11.0.20 Microsoft.Maui.Graphics/11.0.20 Microsoft.Maui.Core/11.0.20
ModelContextProtocol/2.5.0 ModelContextProtocol.Core/2.5.0 Microsoft.Extensions.AI.Abstractions/11.1.0
Microsoft.Extensions.AI/11.1.0 Microsoft.SemanticKernel.Abstractions/1.83.0 Microsoft.SemanticKernel.Core/1.83.0
OpenAI/2.15.0 Socks5/2.0.0 WinUIEx/2.10.0
""".split()

# A megabyte of processor instructions, which hardly anybody calls.
EXCLUDED = {"System.Runtime.Intrinsics"}

KEYWORDS = set(
    "abstract as base bool break byte case catch char checked class const continue decimal default delegate do double "
    "else enum event explicit extern false finally fixed float for foreach goto if implicit in int interface internal "
    "is lock long namespace new null object operator out override params private protected public readonly ref return "
    "sbyte sealed short sizeof stackalloc static string struct switch this throw true try typeof uint ulong unchecked "
    "unsafe ushort using virtual void volatile while".split()
)
PRIMITIVE = {
    1: "void", 2: "bool", 3: "char", 4: "sbyte", 5: "byte", 6: "short", 7: "ushort", 8: "int", 9: "uint", 10: "long",
    11: "ulong", 12: "float", 13: "double", 14: "string", 0x16: "System.TypedReference", 0x18: "nint", 0x19: "nuint",
    0x1C: "object",
}
OPERATORS = dict(
    Addition="+", Subtraction="-", Multiply="*", Division="/", Modulus="%", BitwiseAnd="&", BitwiseOr="|",
    ExclusiveOr="^", LeftShift="<<", RightShift=">>", UnsignedRightShift=">>>", Equality="==", Inequality="!=",
    LessThan="<", GreaterThan=">", LessThanOrEqual="<=", GreaterThanOrEqual=">=", UnaryNegation="-", UnaryPlus="+",
    LogicalNot="!", OnesComplement="~", Increment="++", Decrement="--", True_="true", False_="false",
)

# Columns of the metadata tables: a number is a width, a letter a heap, a name
# another table or a coded index.
CODED = {
    "TypeDefOrRef": (2, [2, 1, 27]), "HasConstant": (2, [4, 8, 23]),
    "HasCustomAttribute": (5, [6, 4, 1, 2, 8, 9, 10, 0, 14, 23, 20, 17, 26, 27, 32, 35, 38, 39, 40, 42, 44, 43]),
    "HasFieldMarshal": (1, [4, 8]), "HasDeclSecurity": (2, [2, 6, 32]), "MemberRefParent": (3, [2, 1, 26, 6, 27]),
    "HasSemantics": (1, [20, 23]), "MethodDefOrRef": (1, [6, 10]), "MemberForwarded": (1, [4, 6]),
    "Implementation": (2, [38, 35, 39]), "CustomAttributeType": (3, [None, None, 6, 10, None]),
    "ResolutionScope": (2, [0, 26, 35, 1]), "TypeOrMethodDef": (1, [2, 6]),
}
TABLES = {
    0: [2, "S", "G", "G", "G"], 1: ["ResolutionScope", "S", "S"], 2: [4, "S", "S", "TypeDefOrRef", "#4", "#6"],
    3: ["#4"], 4: [2, "S", "B"], 5: ["#6"], 6: [4, 2, 2, "S", "B", "#8"], 7: ["#8"], 8: [2, 2, "S"],
    9: ["#2", "TypeDefOrRef"], 10: ["MemberRefParent", "S", "B"], 11: [2, "HasConstant", "B"],
    12: ["HasCustomAttribute", "CustomAttributeType", "B"], 13: ["HasFieldMarshal", "B"],
    14: [2, "HasDeclSecurity", "B"], 15: [2, 4, "#2"], 16: [4, "#4"], 17: ["B"], 18: ["#2", "#20"], 19: ["#20"],
    20: [2, "S", "TypeDefOrRef"], 21: ["#2", "#23"], 22: ["#23"], 23: [2, "S", "B"], 24: [2, "#6", "HasSemantics"],
    25: ["#2", "MethodDefOrRef", "MethodDefOrRef"], 26: ["S"], 27: ["B"], 28: [2, "MemberForwarded", "S", "#26"],
    29: [4, "#4"], 30: [4, 4], 31: [4], 32: [4, 2, 2, 2, 2, 4, "B", "S", "S"], 33: [4], 34: [4, 4, 4],
    35: [2, 2, 2, 2, 4, "B", "S", "S", "B"], 36: [4, "#35"], 37: [4, 4, 4, "#35"], 38: [4, "S", "B"],
    39: [4, 4, "S", "S", "Implementation"], 40: [4, 4, "S", "Implementation"], 41: ["#2", "#2"],
    42: [2, 2, "TypeOrMethodDef", "S"], 43: ["MethodDefOrRef", "B"], 44: ["#42", "TypeDefOrRef"],
}


class Assembly:
    """The tables of one assembly."""

    def __init__(self, data: bytes):
        u16, u32 = (lambda at: struct.unpack_from("<H", data, at)[0]), (lambda at: struct.unpack_from("<I", data, at)[0])
        pe = u32(0x3C)
        if data[:2] != b"MZ" or data[pe:pe + 4] != b"PE\0\0":
            raise ValueError("not an executable")
        count, optional = u16(pe + 6), u16(pe + 20)
        head = pe + 24
        dirs = head + (112 if u16(head) == 0x20B else 96)
        sections = [struct.unpack_from("<IIII", data, head + optional + 40 * i + 8) for i in range(count)]

        def at(rva: int) -> int:
            for size, start, raw, offset in sections:
                if start <= rva < start + max(size, raw):
                    return rva - start + offset
            raise ValueError("no such address")

        cli = u32(dirs + 14 * 8)
        if not cli:
            raise ValueError("not a .NET assembly")
        root = at(u32(at(cli) + 8))
        if data[root:root + 4] != b"BSJB":
            raise ValueError("no metadata")
        here = root + 16 + u32(root + 12)
        streams = {}
        here += 4
        for _ in range(u16(here - 2)):
            offset, size = u32(here), u32(here + 4)
            end = data.index(b"\0", here + 8)
            streams[data[here + 8:end].decode()] = data[root + offset:root + offset + size]
            here = here + 8 + (end - here - 8 + 4) // 4 * 4
        self.strings, self.blobs = streams.get("#Strings", b""), streams.get("#Blob", b"")
        table = streams.get("#~") or streams["#-"]
        heaps, valid = table[6], struct.unpack_from("<Q", table, 8)[0]
        rows, here = {}, 24
        for i in range(64):
            if valid >> i & 1:
                rows[i] = struct.unpack_from("<I", table, here)[0]
                here += 4
        if heaps & 0x40:
            here += 4
        self.rows = {i: [] for i in TABLES}

        def width(column) -> int:
            if isinstance(column, int):
                return column
            if column in ("S", "G", "B"):
                return 4 if heaps >> "SGB".index(column) & 1 else 2
            if column[0] == "#":
                return 4 if rows.get(int(column[1:]), 0) >= 1 << 16 else 2
            bits, targets = CODED[column]
            return 4 if max(rows.get(t, 0) for t in targets if t is not None) >= 1 << (16 - bits) else 2

        for i, count in rows.items():
            widths = [width(c) for c in TABLES[i]]
            shape = struct.Struct("<" + "".join({1: "B", 2: "H", 4: "I"}[w] for w in widths))
            self.rows[i] = [shape.unpack_from(table, here + shape.size * r) for r in range(count)]
            here += shape.size * count

    def text(self, at: int) -> str:
        return self.strings[at:self.strings.index(b"\0", at)].decode("utf-8", "replace")

    def blob(self, at: int) -> bytes:
        size, at = number(self.blobs, at)
        return self.blobs[at:at + size]

    @staticmethod
    def coded(kind: str, value: int):
        bits, targets = CODED[kind]
        return targets[value & (1 << bits) - 1], value >> bits


def number(data: bytes, at: int):
    first = data[at]
    if first < 0x80:
        return first, at + 1
    if first < 0xC0:
        return (first & 0x3F) << 8 | data[at + 1], at + 2
    return (first & 0x1F) << 24 | data[at + 1] << 16 | data[at + 2] << 8 | data[at + 3], at + 4


def word(name: str) -> str:
    return "@" + name if name in KEYWORDS else name


class Writer:
    """One assembly, as C#."""

    def __init__(self, data: bytes):
        a = self.a = Assembly(data)
        r = a.rows
        self.outer = {inner: outer for inner, outer in r[41]}
        self.params = {}
        for i, (index, flags, owner, name) in enumerate(r[42], 1):
            self.params.setdefault(a.coded("TypeOrMethodDef", owner), []).append((index, flags, a.text(name), i))
        for some in self.params.values():
            some.sort()
        self.bounds = {}
        for param, ty in r[44]:
            self.bounds.setdefault(param, []).append(ty)
        self.interfaces = {}
        for ty, interface in r[9]:
            self.interfaces.setdefault(ty, []).append(interface)
        self.attributes = {}
        for owner, ctor, blob in r[12]:
            name = self.attribute(ctor)
            self.attributes.setdefault(a.coded("HasCustomAttribute", owner), {})[name] = blob
        self.semantics = {}
        for flags, method, owner in r[24]:
            self.semantics.setdefault(a.coded("HasSemantics", owner), []).append((flags, method))
        self.properties, self.events = {}, {}
        for table, count, out in ((21, len(r[23]), self.properties), (18, len(r[20]), self.events)):
            for i, (ty, first) in enumerate(r[table]):
                last = r[table][i + 1][1] if i + 1 < len(r[table]) else count + 1
                out[ty] = range(first, last)
        self.nested = {}
        for inner, outer in self.outer.items():
            self.nested.setdefault(outer, []).append(inner)

    # Names.

    def attribute(self, ctor: int) -> str:
        table, row = self.a.coded("CustomAttributeType", ctor)
        if table == 10:
            table, row = self.a.coded("MemberRefParent", self.a.rows[10][row - 1][0])
        elif table == 6:
            owners = self.a.rows[2]
            lo = [i for i, t in enumerate(owners, 1) if t[5] <= row]
            table, row = 2, lo[-1] if lo else 0
        if table not in (1, 2) or not row:
            return ""
        return self.a.text(self.a.rows[table][row - 1][1])

    def has(self, table: int, row: int, name: str) -> bool:
        return name in self.attributes.get((table, row), ())

    def path(self, table: int, row: int) -> list[str]:
        """Names from the outermost class in, the first one with its namespace."""
        a = self.a
        if table == 1:
            scope, name, space = a.rows[1][row - 1]
            up, at = a.coded("ResolutionScope", scope)
            if up == 1 and at:
                return self.path(1, at) + [a.text(name)]
        else:
            _, name, space, *_ = a.rows[2][row - 1]
            if row in self.outer:
                return self.path(2, self.outer[row]) + [a.text(name)]
        space = a.text(space)
        return [f"{space}.{a.text(name)}" if space else a.text(name)]

    def named(self, table: int, row: int, args=()) -> str:
        args, out = list(args), []
        for part in self.path(table, row):
            name, _, count = part.partition("`")
            name = ".".join(word(p) for p in name.split("."))
            if count.isdigit() and args:
                name += "<" + ", ".join(args[:int(count)]) + ">"
                args = args[int(count):]
            out.append(name)
        return ".".join(out)

    def reference(self, coded: int, scope) -> str:
        table, row = self.a.coded("TypeDefOrRef", coded)
        if table == 27:
            return self.type(self.a.blob(self.a.rows[27][row - 1][0]), 0, scope, [])[0]
        full = self.named(table, row)
        return {"System.Object": "object", "System.String": "string"}.get(full, full)

    def type(self, blob: bytes, at: int, scope, names: list):
        """A type of a signature. `scope`: names of the type parameters, of the
        class then of the method; `names`: those of the tuple elements, in order."""
        kind = blob[at]
        at += 1
        if kind in PRIMITIVE:
            return PRIMITIVE[kind], at
        if kind in (0x11, 0x12):
            token, at = number(blob, at)
            return self.named(*self.a.coded("TypeDefOrRef", token)), at
        if kind in (0x13, 0x1E):
            index, at = number(blob, at)
            some = scope[0 if kind == 0x13 else 1]
            return (some[index] if index < len(some) else "object"), at
        if kind == 0x15:
            token, at = number(blob, at + 1)
            count, at = number(blob, at)
            token = self.a.coded("TypeDefOrRef", token)
            tuple_ = self.path(*token)[0].startswith("System.ValueTuple`") and 1 < count < 8
            mine = [names.pop(0) if names else "" for _ in range(count)] if tuple_ else []
            args = []
            for _ in range(count):
                arg, at = self.type(blob, at, scope, names)
                args.append(arg)
            if tuple_:
                return "(" + ", ".join(f"{t} {word(n)}".strip() for t, n in zip(args, mine)) + ")", at
            if self.path(*token)[0] == "System.Nullable`1":
                return args[0] + "?", at
            return self.named(*token, args), at
        if kind == 0x1D:
            of, at = self.type(blob, at, scope, names)
            return of + "[]", at
        if kind == 0x14:
            of, at = self.type(blob, at, scope, names)
            rank, at = number(blob, at)
            for _ in range(2):
                count, at = number(blob, at)
                for _ in range(count):
                    _, at = number(blob, at)
            return of + "[" + "," * (rank - 1) + "]", at
        if kind == 0x0F:
            of, at = self.type(blob, at, scope, names)
            return of + "*", at
        if kind == 0x10:
            of, at = self.type(blob, at, scope, names)
            return "ref " + of, at
        if kind in (0x1F, 0x20):
            _, at = number(blob, at)
            return self.type(blob, at, scope, names)
        if kind == 0x45:
            return self.type(blob, at, scope, names)
        if kind == 0x1B:
            _, _, at = self.signature(blob, at, scope, lambda i: [])
            return "nint", at
        raise ValueError(f"type {kind:#x}")

    def signature(self, blob: bytes, at: int, scope, names):
        flags = blob[at]
        at += 1
        if flags & 0x10:
            _, at = number(blob, at)
        count, at = number(blob, at)
        ret, at = self.type(blob, at, scope, names(0))
        params = []
        for i in range(count):
            if blob[at] == 0x41:
                at += 1
            ty, at = self.type(blob, at, scope, names(i + 1))
            params.append(ty)
        return ret, params, at

    def tuple_names(self, table: int, row: int) -> list:
        blob = self.attributes.get((table, row), {}).get("TupleElementNamesAttribute")
        if not blob:
            return []
        data = self.a.blob(blob)
        count = struct.unpack_from("<I", data, 2)[0]
        out, at = [], 6
        for _ in range(count):
            if data[at] == 0xFF:
                out.append("")
                at += 1
            else:
                size, at = number(data, at)
                out.append(data[at:at + size].decode())
                at += size
        return out

    # Declarations.

    def generics(self, owner, skip: int = 0):
        """`<T, U>` and the `where` clauses; the first `skip` belong to the outer class."""
        some = self.params.get(owner, [])
        names = [p[2] for p in some]
        scope = (names, []) if owner[0] == 2 else None
        return some[skip:], names, scope

    def where(self, some, scope) -> str:
        out = ""
        for _, flags, name, row in some:
            bounds = []
            if flags & 4:
                bounds.append("class")
            if flags & 8:
                bounds.append("struct")
            for ty in self.bounds.get(row, []):
                text = self.reference(ty, scope)
                if text != "System.ValueType":
                    bounds.append(text)
            if flags & 16 and not flags & 8:
                bounds.append("new()")
            if bounds:
                out += f" where {word(name)} : {', '.join(bounds)}"
        return out

    def listed(self, method: int, params: list[str], extension: bool = False) -> str:
        rows, first = self.a.rows[8], self.a.rows[6][method - 1][5]
        last = self.a.rows[6][method][5] if method < len(self.a.rows[6]) else len(rows) + 1
        known = {rows[i - 1][1]: i for i in range(first, last)}
        out = []
        for i, ty in enumerate(params, 1):
            row = known.get(i)
            flags, _, name = rows[row - 1] if row else (0, 0, 0)
            if ty.startswith("ref "):
                ty = ty[4:]
                ty = ("out " if flags & 2 and not flags & 1 else "in " if flags & 1 and not flags & 2 else "ref ") + ty
            if row and (self.has(8, row, "ParamArrayAttribute") or self.has(8, row, "ParamCollectionAttribute")):
                ty = "params " + ty
            if extension and i == 1:
                ty = "this " + ty
            text = f"{ty} {word(self.a.text(name)) if row else f'arg{i}'}"
            out.append(text + (" = default" if flags & 0x10 else ""))
        return ", ".join(out)

    def method(self, row: int, owner: str, scope, interface: bool):
        a = self.a
        _, _, flags, name, blob, _ = a.rows[6][row - 1]
        name = a.text(name)
        if flags & 7 not in (4, 5, 6) or name == ".cctor" or "." in name and name != ".ctor" or "<" in name:
            return None
        priority = self.attributes.get((6, row), {}).get("OverloadResolutionPriorityAttribute")
        level = struct.unpack_from("<i", a.blob(priority), 2)[0] if priority else 0
        some = self.params.get((6, row), [])
        scope = (scope[0], [p[2] for p in some])
        rows, first = a.rows[8], a.rows[6][row - 1][5]
        last = a.rows[6][row][5] if row < len(a.rows[6]) else len(rows) + 1
        known = {rows[i - 1][1]: i for i in range(first, last)}
        names = lambda i: self.tuple_names(8, known[i]) if i in known else []
        ret, params, _ = self.signature(a.blob(blob), 0, scope, names)
        shown = f"[OverloadResolutionPriority({max(-99, min(level, 99))})] " if level else ""
        shown += "" if interface else "public " if flags & 7 == 6 else "protected "
        listed = self.listed(row, params, self.has(6, row, "ExtensionAttribute"))
        if name == ".ctor":
            return f"{shown}{owner}({listed});"
        if flags & 0x10:
            shown += "static "
        if flags & 0x400:
            shown += "" if interface and not flags & 0x10 else "abstract "
        elif flags & 0x40 and not interface:
            shown += "virtual " if flags & 0x100 else "override "
        if name.startswith("op_") and flags & 0x800:
            what = name[3:].removeprefix("Checked")
            if what in ("Implicit", "Explicit"):
                return f"{shown}{what.lower()} operator {ret}({listed});"
            sign = OPERATORS.get(what) or OPERATORS.get(what + "_")
            return f"{shown}{ret} operator {sign}({listed});" if sign and name[3:] == what else None
        if flags & 0x800:
            return None
        generic = "<" + ", ".join(word(p[2]) for p in some) + ">" if some else ""
        return f"{shown}{ret} {word(name)}{generic}({listed}){self.where(some, scope)};"

    def members(self, row: int, scope, interface: bool):
        a = self.a
        _, name, _, _, field, method = a.rows[2][row - 1]
        name = word(a.text(name).partition("`")[0])
        more = row < len(a.rows[2])
        fields = range(field, a.rows[2][row][4] if more else len(a.rows[4]) + 1)
        methods = range(method, a.rows[2][row][5] if more else len(a.rows[6]) + 1)
        for i in fields:
            flags, label, blob = a.rows[4][i - 1]
            if flags & 7 in (4, 5, 6) and "<" not in a.text(label):
                ty = self.type(a.blob(blob), 1, scope, self.tuple_names(4, i))[0].removeprefix("ref ")
                shown = "public " if flags & 7 == 6 else "protected "
                yield f"{shown}{'static ' if flags & 0x10 else ''}{ty} {word(a.text(label))};"
        for i in self.properties.get(row, ()):
            _, label, blob = a.rows[23][i - 1]
            some = {f: m for f, m in self.semantics.get((23, i), [])}
            seen = [a.rows[6][m - 1][2] for f, m in some.items() if f in (1, 2) and a.rows[6][m - 1][2] & 7 in (4, 5, 6)]
            if not seen or "." in a.text(label):
                continue
            names = self.tuple_names(23, i)
            ty, params, _ = self.signature(a.blob(blob), 0, scope, lambda n: names if n == 0 else [])
            flags = max(seen, key=lambda f: f & 7)
            shown = "" if interface else "public " if flags & 7 == 6 else "protected "
            shown += "static " if flags & 0x10 else ""
            if flags & 0x40 and not interface:
                shown += "abstract " if flags & 0x400 else "virtual " if flags & 0x100 else "override "
            body = "{ " + ("get; " if 2 in some else "") + ("set; " if 1 in some else "") + "}"
            label = word(a.text(label))
            if params:
                first = some.get(2) or some.get(1)
                label = f"this[{self.listed(first, params)}]"
            yield f"{shown}{ty.removeprefix('ref ')} {label} {body}"
        for i in self.events.get(row, ()):
            _, label, ty = a.rows[20][i - 1]
            some = [a.rows[6][m - 1][2] for _, m in self.semantics.get((20, i), [])]
            if some and some[0] & 7 in (4, 5, 6) and "." not in a.text(label):
                shown = "" if interface else "public " if some[0] & 7 == 6 else "protected "
                yield f"{shown}{'static ' if some[0] & 0x10 else ''}event {self.reference(ty, scope)} {word(a.text(label))};"
        for i in methods:
            text = self.method(i, name, scope, interface)
            if text:
                yield text

    def declare(self, row: int, indent: str):
        a = self.a
        flags, name, _, base, field, method = a.rows[2][row - 1]
        if flags & 7 not in (1, 2, 4, 7):
            return
        bare = a.text(name).partition("`")[0]
        if "<" in bare:
            return
        outer = len(self.params.get((2, self.outer[row]), [])) if row in self.outer else 0
        some, _, scope = self.generics((2, row), outer)
        generic = "<" + ", ".join(word(p[2]) for p in some) + ">" if some else ""
        above = self.reference(base, scope) if base >> 2 else ""
        shown = indent + ("protected " if flags & 7 == 4 else "public ")
        where = self.where(some, scope)
        if above == "System.Enum":
            last = a.rows[2][row][4] if row < len(a.rows[2]) else len(a.rows[4]) + 1
            names = [word(a.text(a.rows[4][i - 1][1])) for i in range(field, last) if a.rows[4][i - 1][0] & 0x40]
            yield f"{shown}enum {word(bare)} {{ {', '.join(names)} }}"
            return
        if above == "System.MulticastDelegate":
            last = a.rows[2][row][5] if row < len(a.rows[2]) else len(a.rows[6]) + 1
            for i in range(method, last):
                if a.text(a.rows[6][i - 1][3]) == "Invoke":
                    text = self.method(i, bare, scope, True)
                    ret, listed = text.split(" Invoke(", 1)
                    yield f"{shown}delegate {ret} {word(bare)}{generic}({listed[:-1]}{where};"
            return
        interface = flags & 0x20
        struct_ = above == "System.ValueType"
        kind = "interface" if interface else "struct" if struct_ else "class"
        if kind == "class":
            shown += "static " if flags & 0x180 == 0x180 else "abstract " if flags & 0x80 else ""
        bases = [above] if above and not struct_ and above != "object" else []
        bases += [self.reference(i, scope) for i in self.interfaces.get(row, [])]
        listed = " : " + ", ".join(bases) if bases else ""
        yield f"{shown}{kind} {word(bare)}{generic}{listed}{where}"
        yield indent + "{"
        for member in self.members(row, scope, bool(interface)):
            yield f"{indent}    {member}"
        for inner in self.nested.get(row, []):
            yield from self.declare(inner, indent + "    ")
        yield indent + "}"

    def write(self) -> str:
        spaces = {}
        for row, (flags, name, space, *_) in enumerate(self.a.rows[2], 1):
            if row not in self.outer and flags & 7 == 1:
                spaces.setdefault(self.a.text(space), []).append(row)
        out = []
        for space, rows in sorted(spaces.items()):
            indent = "    " if space else ""
            lines = [line for row in rows for line in self.declare(row, indent)]
            if lines:
                out += [f"namespace {'.'.join(map(word, space.split('.')))}", "{", *lines, "}"] if space else lines
        return "\n".join(out) + "\n"


def fetch(package: str, version: str):
    url = NUGET.format(package.lower(), version)
    request = urllib.request.Request(url, headers={"User-Agent": "declarations-fetcher"})
    with urllib.request.urlopen(request, timeout=180) as answer:
        return url, zipfile.ZipFile(io.BytesIO(answer.read()))


def licence(package: zipfile.ZipFile) -> str:
    spec = next(n for n in package.namelist() if n.endswith(".nuspec") and "/" not in n)
    text = package.read(spec).decode("utf-8-sig", "replace")
    found = re.search(r'<license type="expression">([^<]*)<', text)
    if found:
        return found[1].strip()
    # A licence file of their own, by its words.
    for name in package.namelist():
        if re.fullmatch(r"(?i)([^/]*/)?licen[cs]e[^/]*", name):
            words = package.read(name).decode("utf-8", "replace")
            if "Permission is hereby granted, free of charge" in words:
                return "MIT"
            if "Apache License" in words and "Version 2.0" in words:
                return "Apache-2.0"
    # Older packages only link to their licence.
    link = re.search(r"<licenseUrl>([^<]*)<", text)
    for name, words in (("MIT", ("/MIT", "microsoft.com/fwlink", "/dotnet/")), ("Apache-2.0", ("apache.org", "/Apache-2.0", "/xunit/"))):
        if link and any(w in link[1] for w in words):
            return name
    return link[1] if link else "unknown"


def age(framework: str):
    """The best of the frameworks a package is built for."""
    modern = re.fullmatch(r"net(\d+)\.(\d+)", framework)
    if modern:
        return 3, int(modern[1]), int(modern[2])
    other = re.fullmatch(r"(netcoreapp|netstandard)(\d+)\.(\d+)", framework)
    if other:
        return (2 if other[1] == "netcoreapp" else 1), int(other[2]), int(other[3])
    return 0, int((re.sub(r"\D", "", framework) or "0")[:3].ljust(3, "0")), 0


def assemblies(package: zipfile.ZipFile) -> list[str]:
    for root in ("ref", "lib"):
        some = {}
        for name in package.namelist():
            parts = name.split("/")
            if len(parts) == 3 and parts[0] == root and name.endswith(".dll"):
                some.setdefault(parts[1], []).append(name)
            elif len(parts) == 2 and parts[0] == root and name.endswith(".dll"):
                some.setdefault("", []).append(name)
        if some:
            plain = [f for f in some if "-" not in f] or list(some)
            best = max(plain, key=age)
            # Moved out of the way for the newest frameworks, still part of the package.
            names = {Path(n).name for many in some.values() for n in many} - {Path(n).name for n in some[best]}
            moved = {}
            for name in package.namelist():
                parts = name.split("/")
                if len(parts) == 3 and parts[0] == "buildTransitive" and parts[2] in names:
                    moved.setdefault(parts[1], []).append(name)
            return some[best] + (moved[max(moved, key=age)] if moved else [])
    return []


def main() -> None:
    args = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    args.add_argument("dest", nargs="?", default="target/declarations/csharp")
    args.add_argument("--only", help="packages whose name holds this word")
    args.add_argument("--package", action="append", metavar="NAME/VERSION",
                      help="this package alone, at the version a project asks for")
    args.add_argument("--net", type=int, choices=STD, default=10,
                      help="8: the library of .NET 8 alone, in `std8`, for projects that target it or something older")
    args = args.parse_args()
    dest = Path(args.dest).expanduser()
    std = "std" if args.net == 10 else f"std{args.net}"
    wanted = [(std, *p.split("/")) for p in (*STD[args.net], *EXTENSIONS)]
    if args.net == 10:
        wanted += [("packages", *p.split("/")) for p in PACKAGES]
    if args.package:
        wanted = [("packages", *p.split("/")) for p in args.package]
    notes = dest / "SOURCES.tsv"
    sources = {}
    if notes.exists():
        for line in notes.read_text().splitlines():
            group, package, *_ = line.split("\t")
            if (dest / group / package).is_dir():
                sources[group, package] = line
    for group, package, version in wanted:
        if args.only and args.only.lower() not in package.lower():
            continue
        try:
            url, archive = fetch(package, version)
        except OSError as error:
            print(f"{package} {version}: {error}")
            continue
        terms = licence(archive)
        if not (set(re.split(r"\s+OR\s+|[()]", terms)) & LICENCES):
            print(f"{package} {version}: licence {terms}, left out")
            continue
        folder = dest / group / package
        shutil.rmtree(folder, ignore_errors=True)
        size = 0
        for name in assemblies(archive):
            if Path(name).stem in EXCLUDED:
                continue
            try:
                text = Writer(archive.read(name)).write()
            except ValueError as error:
                print(f"{name}: {error}")
                continue
            if len(text) > 1:
                folder.mkdir(parents=True, exist_ok=True)
                (folder / (Path(name).stem + ".cs")).write_text(text)
                size += len(text)
        print(f"{package} {version}: {size / 1e3:.0f} kB, {terms}")
        sources[group, package] = f"{group}\t{package}\t{version}\t{terms}\t{url}"
    notes.write_text("\n".join(sources.values()) + "\n")


if __name__ == "__main__":
    main()
