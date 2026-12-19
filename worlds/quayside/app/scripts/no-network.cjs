const net = require("node:net");
const dns = require("node:dns");

globalThis.__quaysideOfflineGuard = true;

const LOCAL = new Set(["127.0.0.1", "::1", "localhost", "::ffff:127.0.0.1"]);

function refuse(what) {
  const err = new Error(`quayside offline guard: refused ${what}`);
  err.code = "EQUAYSIDEOFFLINE";
  return err;
}

const connect = net.Socket.prototype.connect;
net.Socket.prototype.connect = function (...args) {
  const opts = typeof args[0] === "object" && args[0] !== null ? (Array.isArray(args[0]) ? args[0][0] : args[0]) : { port: args[0], host: args[1] };
  if (opts && !opts.path) {
    const host = opts.host ?? "localhost";
    if (!LOCAL.has(host)) {
      process.stderr.write(`quayside offline guard: blocked connect to ${host}:${opts.port}\n`);
      throw refuse(`connect to ${host}:${opts.port}`);
    }
  }
  return connect.apply(this, args);
};

const lookup = dns.lookup;
dns.lookup = function (hostname, ...rest) {
  if (!LOCAL.has(hostname)) {
    process.stderr.write(`quayside offline guard: blocked DNS lookup of ${hostname}\n`);
    const cb = rest[rest.length - 1];
    if (typeof cb === "function") return process.nextTick(() => cb(refuse(`DNS lookup of ${hostname}`)));
    throw refuse(`DNS lookup of ${hostname}`);
  }
  return lookup.call(this, hostname, ...rest);
};
