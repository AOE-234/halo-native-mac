// ms-compiler.exe: asks a real d3dcompiler_47.dll, so that our own readers have something to agree with.
//
//   ms-compiler.exe reflect SHADERS.pack OUT.txt      everything D3DReflect and D3DGetInputSignatureBlob say
//   ms-compiler.exe compile TEXT PROFILE OUT.dxbc     D3DCompile as halo3.dll calls it (name "temp", entry "main")
//   ms-compiler.exe variant TEXT PROFILE ENTRY FLAGS OUT.dxbc [MACRO[=VALUE] ...]
//                                                     D3DCompile as halo2.dll calls it, includes from the text's folder
//
// Test tool only: it runs in a private copy of the Windows runtime and is never part of the app. The interfaces are
// written out here from Microsoft's documentation of d3d11shader.h, so no foreign header is used.
// SHADERS.pack: for each shader a 4-byte length and its bytes. OUT.txt has the lines of hn_shaders::reflect::dump.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>

typedef struct {
  UINT Version; const char *Creator;
  UINT v[36]; // Flags .. cTextureStoreInstructions, all 4 bytes each, in the order of D3D11_SHADER_DESC
} ShaderDesc;
typedef struct { const char *Name; UINT Type, Variables, Size, Flags; } BufferDesc;
typedef struct {
  const char *Name; UINT Start, Size, Flags; const BYTE *Default; UINT Texture, TextureSize, Sampler, SamplerSize;
} VariableDesc;
typedef struct { UINT Class, Type, Rows, Columns, Elements, Members, Offset; const char *Name; } TypeDesc;
typedef struct { const char *Name; UINT Type, Point, Count, Flags, Return, Dimension, Samples; } BindDesc;
typedef struct {
  const char *Name; UINT Index, Register, SystemValue, Component; BYTE Mask, ReadWrite; UINT Stream, MinPrecision;
} ParameterDesc;

typedef struct { void **f; } Object;
#define CALL(ret, object, slot, types, ...) ((ret(*) types)((Object *)(object))->f[slot])((object), __VA_ARGS__)
#define CALL0(ret, object, slot) ((ret(*)(void *))((Object *)(object))->f[slot])(object)

typedef HRESULT (*Reflect)(const void *, SIZE_T, const GUID *, void **);
typedef HRESULT (*SignatureBlob)(const void *, SIZE_T, void **);
typedef HRESULT (*Compile)(const void *, SIZE_T, const char *, const void *, void *, const char *, const char *, UINT,
                           UINT, void **, void **);

static FILE *out;
static const char *text(const char *s) { return s ? s : "(null)"; }

static void type_lines(void *type, int depth) {
  TypeDesc d; memset(&d, 0, sizeof d);
  HRESULT hr = CALL(HRESULT, type, 0, (void *, TypeDesc *), &d);
  if (hr) { fprintf(out, "%*stype failed %08lx\n", depth, "", hr); return; }
  fprintf(out, "%*stype %u %u %u %u %u %u %u %s\n", depth, "", d.Class, d.Type, d.Rows, d.Columns, d.Elements, d.Members,
          d.Offset, text(d.Name));
  for (UINT i = 0; i < d.Members; i++) {
    fprintf(out, "%*smember %s\n", depth, "", text(CALL(const char *, type, 3, (void *, UINT), i)));
    type_lines(CALL(void *, type, 1, (void *, UINT), i), depth + 1);
  }
}

static void parameters(void *r, const char *label, int slot, UINT count) {
  for (UINT i = 0; i < count; i++) {
    ParameterDesc d; memset(&d, 0, sizeof d);
    HRESULT hr = CALL(HRESULT, r, slot, (void *, UINT, ParameterDesc *), i, &d);
    if (hr) { fprintf(out, "%s failed %08lx\n", label, hr); continue; }
    fprintf(out, "%s %s %u %u %u %u %u %u %u %u\n", label, text(d.Name), d.Index, d.Register, d.SystemValue, d.Component,
            d.Mask, d.ReadWrite, d.Stream, d.MinPrecision);
  }
}

static void one(Reflect reflect, SignatureBlob signature, const BYTE *code, UINT size) {
  static const GUID IID = {0x8d536ca1, 0x0cca, 0x4956, {0xa8, 0x37, 0x78, 0x69, 0x63, 0x75, 0x55, 0x84}};
  fprintf(out, "shader ");
  for (int i = 4; i < 20; i++) fprintf(out, "%02x", code[i]);
  fprintf(out, "\n");
  void *r = NULL;
  HRESULT hr = reflect(code, size, &IID, &r);
  if (hr) fprintf(out, "reflect failed %08lx\n", hr);
  if (!hr) {
    ShaderDesc d; memset(&d, 0, sizeof d);
    CALL(HRESULT, r, 3, (void *, ShaderDesc *), &d);
    fprintf(out, "desc %u", d.Version);
    for (int i = 0; i < 36; i++) fprintf(out, " %u", d.v[i]);
    fprintf(out, "\ncreator %s\n", text(d.Creator));
    UINT x = 0, y = 0, z = 0, level = 0;
    UINT total = CALL(UINT, r, 20, (void *, UINT *, UINT *, UINT *), &x, &y, &z);
    HRESULT lhr = CALL(HRESULT, r, 19, (void *, UINT *), &level);
    fprintf(out, "counts %u %u %u %u %u %d %u\n", CALL0(UINT, r, 12), CALL0(UINT, r, 13), CALL0(UINT, r, 14),
            CALL0(UINT, r, 15), CALL0(UINT, r, 16), CALL0(BOOL, r, 17), CALL0(UINT, r, 18));
    unsigned long long needs = CALL0(unsigned long long, r, 21);
    fprintf(out, "level %08lx %x\ngroup %u %u %u %u\nneeds %llx\n", lhr, level, x, y, z, total, needs);
    for (UINT i = 0; i < d.v[1]; i++) {
      void *b = CALL(void *, r, 4, (void *, UINT), i);
      BufferDesc bd; memset(&bd, 0, sizeof bd);
      CALL(HRESULT, b, 0, (void *, BufferDesc *), &bd);
      fprintf(out, "buffer %s %u %u %u %u\n", text(bd.Name), bd.Type, bd.Variables, bd.Size, bd.Flags);
      for (UINT j = 0; j < bd.Variables; j++) {
        void *v = CALL(void *, b, 1, (void *, UINT), j);
        VariableDesc vd; memset(&vd, 0, sizeof vd);
        CALL(HRESULT, v, 0, (void *, VariableDesc *), &vd);
        fprintf(out, " variable %s %u %u %u %u %u %u %u ", text(vd.Name), vd.Start, vd.Size, vd.Flags, vd.Texture,
                vd.TextureSize, vd.Sampler, vd.SamplerSize);
        if (!vd.Default) fprintf(out, "-");
        for (UINT k = 0; vd.Default && k < vd.Size; k++) fprintf(out, "%02x", vd.Default[k]);
        fprintf(out, "\n");
        type_lines(CALL0(void *, v, 1), 2);
      }
    }
    for (UINT i = 0; i < d.v[2]; i++) {
      BindDesc b; memset(&b, 0, sizeof b);
      CALL(HRESULT, r, 6, (void *, UINT, BindDesc *), i, &b);
      fprintf(out, "bind %s %u %u %u %u %u %u %u\n", text(b.Name), b.Type, b.Point, b.Count, b.Flags, b.Return,
              b.Dimension, b.Samples);
    }
    parameters(r, "in", 7, d.v[3]);
    parameters(r, "out", 8, d.v[4]);
    parameters(r, "patch", 9, d.v[27]);
    CALL0(ULONG, r, 2);
  }
  void *blob = NULL;
  hr = signature(code, size, &blob);
  if (hr) { fprintf(out, "signature failed %08lx\n", hr); return; }
  const BYTE *p = CALL0(const BYTE *, blob, 3);
  SIZE_T n = CALL0(SIZE_T, blob, 4);
  fprintf(out, "signature ");
  for (SIZE_T i = 0; i < n; i++) fprintf(out, "%02x", p[i]);
  fprintf(out, "\n");
  CALL0(ULONG, blob, 2);
}

static BYTE *whole(const char *path, long *size) {
  FILE *f = fopen(path, "rb");
  if (!f) { printf("cannot open %s\n", path); exit(2); }
  fseek(f, 0, SEEK_END); *size = ftell(f); fseek(f, 0, SEEK_SET);
  BYTE *b = malloc(*size + 1);
  if (!b || fread(b, 1, *size, f) != (size_t)*size) { printf("cannot read %s\n", path); exit(2); }
  fclose(f);
  return b;
}

int main(int argc, char **argv) {
  HMODULE dll = LoadLibraryA("d3dcompiler_47.dll");
  if (!dll) { printf("no d3dcompiler_47.dll: %lu\n", GetLastError()); return 2; }
  char where[MAX_PATH] = ""; GetModuleFileNameA(dll, where, sizeof where);
  printf("compiler: %s\n", where);
  long size;
  if (argc == 4 && !strcmp(argv[1], "reflect")) {
    Reflect reflect = (Reflect)(void *)GetProcAddress(dll, "D3DReflect");
    SignatureBlob signature = (SignatureBlob)(void *)GetProcAddress(dll, "D3DGetInputSignatureBlob");
    BYTE *pack = whole(argv[2], &size);
    if (!reflect || !signature || !(out = fopen(argv[3], "wb"))) { printf("cannot start\n"); return 2; }
    setvbuf(out, NULL, _IOFBF, 1 << 20);
    int count = 0;
    for (long at = 0; at + 4 <= size; count++) {
      UINT n; memcpy(&n, pack + at, 4);
      if (n < 32 || n > (UINT)(size - at - 4)) { printf("bad pack at %ld\n", at); return 2; }
      one(reflect, signature, pack + at + 4, n);
      at += 4 + n;
    }
    fprintf(out, "end %d\n", count);
    if (fclose(out)) { printf("cannot write\n"); return 2; }
    printf("asked about %d shaders\n", count);
    return 0;
  }
  if (argc == 5 && !strcmp(argv[1], "compile")) {
    Compile compile = (Compile)(void *)GetProcAddress(dll, "D3DCompile");
    BYTE *source = whole(argv[2], &size);
    void *code = NULL, *errors = NULL;
    if (!compile) return 2;
    HRESULT hr = compile(source, size, "temp", NULL, NULL, "main", argv[3], 0, 0, &code, &errors);
    if (errors) printf("says: %s\n", CALL0(const char *, errors, 3));
    if (hr) { printf("compile failed %08lx\n", hr); return 1; }
    if (!(out = fopen(argv[4], "wb"))) return 2;
    SIZE_T n = CALL0(SIZE_T, code, 4);
    if (fwrite(CALL0(void *, code, 3), 1, n, out) != n || fclose(out)) return 2;
    printf("%s: %llu bytes\n", argv[4], (unsigned long long)n);
    return 0;
  }
  if (argc >= 7 && !strcmp(argv[1], "variant")) {
    struct { const char *name, *value; } macros[256] = {{0}};
    Compile compile = (Compile)(void *)GetProcAddress(dll, "D3DCompile");
    BYTE *source = whole(argv[2], &size);
    void *code = NULL, *errors = NULL;
    if (!compile || argc - 7 > 255) return 2;
    for (int i = 7; i < argc; i++) {
      char *value = strchr(argv[i], '=');
      if (value) *value++ = 0;
      macros[i - 7].name = argv[i];
      macros[i - 7].value = value ? value : "1";
    }
    HRESULT hr = compile(source, size, argv[2], macros, (void *)1 /* D3D_COMPILE_STANDARD_FILE_INCLUDE */, argv[4], argv[3],
                         strtoul(argv[5], NULL, 0), 0, &code, &errors);
    if (hr && errors) printf("says: %s\n", CALL0(const char *, errors, 3));
    if (hr) { printf("compile failed %08lx\n", hr); return 1; }
    if (!(out = fopen(argv[6], "wb"))) return 2;
    SIZE_T n = CALL0(SIZE_T, code, 4);
    if (fwrite(CALL0(void *, code, 3), 1, n, out) != n || fclose(out)) return 2;
    printf("%s: %llu bytes\n", argv[6], (unsigned long long)n);
    return 0;
  }
  printf("usage: ms-compiler reflect PACK OUT | compile TEXT PROFILE OUT | variant TEXT PROFILE ENTRY FLAGS OUT [MACRO[=VALUE] ...]\n");
  return 2;
}
