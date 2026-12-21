// Package cli implementa gncctl: un subcomando por servicio del contrato
// gnucash.v1 (book, account, tx, price, split, lot, watch, sx, budget, customer,
// vendor, invoice, payment).
package cli

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"text/tabwriter"
	"time"

	"github.com/spf13/cobra"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

// opts son las opciones globales, compartidas por todos los subcomandos.
type opts struct {
	server  string
	output  string
	timeout time.Duration
}

// client agrupa los stubs de los servicios sobre una conexión.
type client struct {
	book     pb.BookServiceClient
	account  pb.AccountServiceClient
	tx       pb.TransactionServiceClient
	price    pb.PriceServiceClient
	lot      pb.LotServiceClient
	sx       pb.ScheduledServiceClient
	budget   pb.BudgetServiceClient
	business pb.BusinessServiceClient
}

func Execute() int {
	if err := newRoot().Execute(); err != nil {
		if s, ok := status.FromError(err); ok {
			fmt.Fprintf(os.Stderr, "error: %s: %s\n", s.Code(), s.Message())
		} else {
			fmt.Fprintf(os.Stderr, "error: %s\n", err)
		}
		return 1
	}
	return 0
}

func newRoot() *cobra.Command {
	o := &opts{}
	root := &cobra.Command{
		Use:           "gncctl",
		Short:         "Opera un libro de GnuCash a través de gnucash-engine-server",
		SilenceUsage:  true,
		SilenceErrors: true,
	}
	server := os.Getenv("GNCCTL_SERVER")
	if server == "" {
		server = "localhost:50051"
	}
	root.PersistentFlags().StringVarP(&o.server, "server", "s", server, "dirección del servidor (o $GNCCTL_SERVER)")
	root.PersistentFlags().StringVarP(&o.output, "output", "o", "table", "formato de salida: table | json")
	root.PersistentFlags().DurationVar(&o.timeout, "timeout", 10*time.Second, "tiempo máximo por operación")

	root.AddCommand(bookCmd(o), accountCmd(o), txCmd(o), priceCmd(o), splitCmd(o), lotCmd(o),
		watchCmd(o), sxCmd(o), budgetCmd(o), customerCmd(o), vendorCmd(o), invoiceCmd(o), paymentCmd(o))
	return root
}

// run abre la conexión, ejecuta f con un contexto con timeout y muestra el
// resultado: como JSON (protojson) o con la función de tabla del comando.
func run[M proto.Message](o *opts, f func(context.Context, *client) (M, error), table func(*tabwriter.Writer, M)) error {
	if o.output != "table" && o.output != "json" {
		return errors.New("--output debe ser table o json")
	}
	conn, err := grpc.NewClient(o.server, grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		return err
	}
	defer conn.Close()
	c := &client{
		book:     pb.NewBookServiceClient(conn),
		account:  pb.NewAccountServiceClient(conn),
		tx:       pb.NewTransactionServiceClient(conn),
		price:    pb.NewPriceServiceClient(conn),
		lot:      pb.NewLotServiceClient(conn),
		sx:       pb.NewScheduledServiceClient(conn),
		budget:   pb.NewBudgetServiceClient(conn),
		business: pb.NewBusinessServiceClient(conn),
	}
	ctx, cancel := context.WithTimeout(context.Background(), o.timeout)
	defer cancel()

	res, err := f(ctx, c)
	if err != nil {
		return err
	}
	if o.output == "json" {
		// protojson varía los espacios a propósito; se normalizan para que la
		// salida sea estable y fácil de procesar en scripts.
		b, err := protojson.Marshal(res)
		if err != nil {
			return err
		}
		var out bytes.Buffer
		if err := json.Indent(&out, b, "", "  "); err != nil {
			return err
		}
		fmt.Println(out.String())
		return nil
	}
	w := tabwriter.NewWriter(os.Stdout, 0, 2, 2, ' ', 0)
	table(w, res)
	return w.Flush()
}

func row(w *tabwriter.Writer, cols ...any) {
	for i, c := range cols {
		if i > 0 {
			fmt.Fprint(w, "\t")
		}
		fmt.Fprint(w, c)
	}
	fmt.Fprintln(w)
}
