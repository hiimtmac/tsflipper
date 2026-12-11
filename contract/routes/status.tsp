import "@typespec/http";
import "../models/status.tsp";

using Http;

namespace TailscaleLocal;

@get
@route("/status")
op getStatus(@query peers?: boolean): Status;
