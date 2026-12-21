// gncctl: CLI para operar un libro de GnuCash a través de gnucash-engine-server.
package main

import (
	"os"

	"gnucash-api/clients/go/internal/cli"
)

func main() {
	os.Exit(cli.Execute())
}
