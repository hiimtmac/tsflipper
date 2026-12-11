import "@typespec/http";

using Http;

namespace TailscaleLocal;

/** JSON error body: EditPrefs failures (400) and some 500s are encoded as resJSON. */
@error
model ApiError {
  @statusCode _: 400 | 500;
  Error?: string;
}
