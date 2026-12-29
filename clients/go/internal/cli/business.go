package cli

import (
	"context"
	"fmt"
	"text/tabwriter"

	"github.com/spf13/cobra"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

// ------------------------------------------------------------ clientes y proveedores

// partyRPCs son las tres RPC de un tipo de dueño (cliente o proveedor).
type partyRPCs struct {
	create func(context.Context, *client, *pb.CreatePartyRequest) (*pb.Party, error)
	list   func(context.Context, *client, *pb.ListPartiesRequest) (*pb.ListPartiesResponse, error)
	get    func(context.Context, *client, *pb.GetPartyRequest) (*pb.Party, error)
}

func customerCmd(o *opts) *cobra.Command {
	return partyCmd(o, "customer", "Clientes (BusinessService)", partyRPCs{
		create: func(ctx context.Context, c *client, r *pb.CreatePartyRequest) (*pb.Party, error) {
			return c.business.CreateCustomer(ctx, r)
		},
		list: func(ctx context.Context, c *client, r *pb.ListPartiesRequest) (*pb.ListPartiesResponse, error) {
			return c.business.ListCustomers(ctx, r)
		},
		get: func(ctx context.Context, c *client, r *pb.GetPartyRequest) (*pb.Party, error) {
			return c.business.GetCustomer(ctx, r)
		},
	})
}

func vendorCmd(o *opts) *cobra.Command {
	return partyCmd(o, "vendor", "Proveedores (BusinessService)", partyRPCs{
		create: func(ctx context.Context, c *client, r *pb.CreatePartyRequest) (*pb.Party, error) {
			return c.business.CreateVendor(ctx, r)
		},
		list: func(ctx context.Context, c *client, r *pb.ListPartiesRequest) (*pb.ListPartiesResponse, error) {
			return c.business.ListVendors(ctx, r)
		},
		get: func(ctx context.Context, c *client, r *pb.GetPartyRequest) (*pb.Party, error) {
			return c.business.GetVendor(ctx, r)
		},
	})
}

func partyTable(w *tabwriter.Writer, parties ...*pb.Party) {
	row(w, "GUID", "ID", "NAME", "CURRENCY", "BALANCE", "ACTIVE")
	for _, p := range parties {
		row(w, p.Guid, p.Id, p.Name, p.Currency, FormatNumeric(p.Balance), p.Active)
	}
}

func partyCmd(o *opts, use, short string, rpc partyRPCs) *cobra.Command {
	cmd := &cobra.Command{Use: use, Short: short}

	req := &pb.CreatePartyRequest{}
	create := &cobra.Command{
		Use:     "create NAME",
		Short:   "Crea un " + use,
		Example: fmt.Sprintf("  gncctl %s create ACME --currency USD --email pagos@acme.test", use),
		Args:    cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			req.Name = args[0]
			return run(o, func(ctx context.Context, c *client) (*pb.Party, error) {
				return rpc.create(ctx, c, req)
			}, func(w *tabwriter.Writer, p *pb.Party) { partyTable(w, p) })
		},
	}
	f := create.Flags()
	f.StringVar(&req.Id, "id", "", "identificador visible (por defecto el siguiente número)")
	f.StringVarP(&req.Currency, "currency", "c", "", "moneda ISO 4217")
	f.StringVar(&req.Notes, "notes", "", "notas")
	f.StringVar(&req.Email, "email", "", "correo de facturación")
	_ = create.MarkFlagRequired("currency")

	lreq := &pb.ListPartiesRequest{}
	list := &cobra.Command{
		Use:   "list",
		Short: "Lista los " + use + "s",
		Args:  cobra.NoArgs,
		RunE: func(_ *cobra.Command, _ []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.ListPartiesResponse, error) {
				return rpc.list(ctx, c, lreq)
			}, func(w *tabwriter.Writer, r *pb.ListPartiesResponse) { partyTable(w, r.Parties...) })
		},
	}
	list.Flags().BoolVar(&lreq.IncludeInactive, "all", false, "incluye los inactivos")

	get := &cobra.Command{
		Use:   "get GUID",
		Short: "Muestra un " + use,
		Args:  cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.Party, error) {
				return rpc.get(ctx, c, &pb.GetPartyRequest{Guid: args[0]})
			}, func(w *tabwriter.Writer, p *pb.Party) { partyTable(w, p) })
		},
	}

	cmd.AddCommand(create, list, get)
	return cmd
}

// ------------------------------------------------------------ facturas

func invoiceCmd(o *opts) *cobra.Command {
	cmd := &cobra.Command{Use: "invoice", Short: "Facturas de clientes y de proveedores (BusinessService)"}
	cmd.AddCommand(invoiceCreate(o), invoiceAddEntry(o), invoicePost(o), invoiceGet(o), invoiceList(o))
	return cmd
}

func invoiceTable(w *tabwriter.Writer, i *pb.Invoice) {
	row(w, "guid:", i.Guid)
	row(w, "id:", i.Id)
	row(w, "type:", i.Type)
	row(w, "owner:", i.OwnerName+" ("+i.OwnerGuid+")")
	row(w, "opened:", FormatDate(i.DateOpened))
	row(w, "total:", FormatNumeric(i.Total)+" "+i.Currency)
	if i.Posted {
		row(w, "posted:", FormatDate(i.DatePosted)+"  due "+FormatDate(i.DateDue))
		row(w, "balance due:", FormatNumeric(i.BalanceDue))
		row(w, "paid:", i.Paid)
		row(w, "transaction:", i.PostedTransactionGuid)
	} else {
		row(w, "posted:", false)
	}
	if i.Notes != "" {
		row(w, "notes:", i.Notes)
	}
	row(w)
	row(w, "DATE", "DESCRIPTION", "QTY", "PRICE", "VALUE", "ACCOUNT")
	for _, e := range i.Entries {
		row(w, FormatDate(e.Date), e.Description, FormatNumeric(e.Quantity), FormatNumeric(e.Price),
			FormatNumeric(e.Value), e.AccountFullName)
	}
}

func invoiceCreate(o *opts) *cobra.Command {
	var date string
	req := &pb.CreateInvoiceRequest{}
	cmd := &cobra.Command{
		Use:     "create OWNER_GUID",
		Short:   "Crea una factura vacía para un cliente (invoice) o un proveedor (bill)",
		Example: "  gncctl invoice create 3f1c… --date 2026-12-01 --notes diciembre",
		Args:    cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			var err error
			if req.DateOpened, err = ParseDate(date); err != nil {
				return err
			}
			req.OwnerGuid = args[0]
			return run(o, func(ctx context.Context, c *client) (*pb.Invoice, error) {
				return c.business.CreateInvoice(ctx, req)
			}, invoiceTable)
		},
	}
	f := cmd.Flags()
	f.StringVar(&req.Id, "id", "", "número de factura (por defecto el siguiente)")
	f.StringVarP(&req.Currency, "currency", "c", "", "moneda (por defecto la del dueño)")
	f.StringVarP(&date, "date", "d", "", "fecha de apertura YYYY-MM-DD (por defecto hoy)")
	f.StringVar(&req.Notes, "notes", "", "notas")
	return cmd
}

func invoiceAddEntry(o *opts) *cobra.Command {
	var date, qty, price, account string
	req := &pb.AddInvoiceEntryRequest{}
	cmd := &cobra.Command{
		Use:     "add-entry INVOICE_GUID",
		Short:   "Agrega una línea (cantidad × precio) a una factura sin publicar",
		Example: `  gncctl invoice add-entry 9a0b… --account Ingresos:Ventas --qty 2 --price 50 --description "Consultoría"`,
		Args:    cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			var err error
			if req.Date, err = ParseOptDate(date); err != nil {
				return err
			}
			if req.Quantity, err = ParseNumeric(qty); err != nil {
				return err
			}
			if req.Price, err = ParseNumeric(price); err != nil {
				return err
			}
			req.InvoiceGuid = args[0]
			req.Account = ParseAccountRef(account)
			return run(o, func(ctx context.Context, c *client) (*pb.Invoice, error) {
				return c.business.AddInvoiceEntry(ctx, req)
			}, invoiceTable)
		},
	}
	f := cmd.Flags()
	f.StringVarP(&account, "account", "a", "", "cuenta en la moneda de la factura: ingreso (cliente), gasto (proveedor), activo, pasivo o tarjeta")
	f.StringVar(&qty, "qty", "1", "cantidad")
	f.StringVar(&price, "price", "", "precio unitario exacto")
	f.StringVar(&req.Description, "description", "", "descripción")
	f.StringVar(&req.Action, "action", "", "acción (Hours, Material…)")
	f.StringVarP(&date, "date", "d", "", "fecha YYYY-MM-DD (por defecto la de apertura)")
	_ = cmd.MarkFlagRequired("account")
	_ = cmd.MarkFlagRequired("price")
	return cmd
}

func invoicePost(o *opts) *cobra.Command {
	var date, due, account string
	req := &pb.PostInvoiceRequest{}
	cmd := &cobra.Command{
		Use:     "post INVOICE_GUID",
		Short:   "Publica la factura en A/R (cliente) o A/P (proveedor)",
		Example: "  gncctl invoice post 9a0b… --account Activos:CxC --date 2026-12-02 --due 2026-12-30",
		Args:    cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			var err error
			if req.PostDate, err = ParseDate(date); err != nil {
				return err
			}
			if req.DueDate, err = ParseOptDate(due); err != nil {
				return err
			}
			req.InvoiceGuid = args[0]
			req.Account = ParseAccountRef(account)
			return run(o, func(ctx context.Context, c *client) (*pb.Invoice, error) {
				return c.business.PostInvoice(ctx, req)
			}, invoiceTable)
		},
	}
	f := cmd.Flags()
	f.StringVarP(&account, "account", "a", "", "cuenta A/R o A/P")
	f.StringVarP(&date, "date", "d", "", "fecha de publicación YYYY-MM-DD (por defecto hoy)")
	f.StringVar(&due, "due", "", "vencimiento YYYY-MM-DD (por defecto la de publicación)")
	f.StringVar(&req.Memo, "memo", "", "memo de la transacción")
	f.BoolVar(&req.AccumulateSplits, "accumulate", true, "une las líneas de la misma cuenta en un split")
	_ = cmd.MarkFlagRequired("account")
	return cmd
}

func invoiceGet(o *opts) *cobra.Command {
	return &cobra.Command{
		Use:   "get GUID",
		Short: "Muestra una factura con sus líneas",
		Args:  cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.Invoice, error) {
				return c.business.GetInvoice(ctx, &pb.GetInvoiceRequest{Guid: args[0]})
			}, invoiceTable)
		},
	}
}

func invoiceList(o *opts) *cobra.Command {
	req := &pb.ListInvoicesRequest{}
	cmd := &cobra.Command{
		Use:   "list",
		Short: "Lista las facturas",
		Args:  cobra.NoArgs,
		RunE: func(_ *cobra.Command, _ []string) error {
			return run(o, func(ctx context.Context, c *client) (*pb.ListInvoicesResponse, error) {
				return c.business.ListInvoices(ctx, req)
			}, func(w *tabwriter.Writer, r *pb.ListInvoicesResponse) {
				row(w, "GUID", "ID", "TYPE", "OWNER", "TOTAL", "POSTED", "DUE", "PAID")
				for _, i := range r.Invoices {
					row(w, i.Guid, i.Id, i.Type, i.OwnerName, FormatNumeric(i.Total)+" "+i.Currency,
						i.Posted, FormatDate(i.DateDue), i.Paid)
				}
			})
		},
	}
	cmd.Flags().StringVar(&req.OwnerGuid, "owner", "", "solo las de este cliente o proveedor (GUID)")
	return cmd
}

// ------------------------------------------------------------ pagos

func paymentCmd(o *opts) *cobra.Command {
	cmd := &cobra.Command{Use: "payment", Short: "Pagos de clientes y a proveedores (BusinessService)"}
	cmd.AddCommand(paymentApply(o))
	return cmd
}

func paymentApply(o *opts) *cobra.Command {
	var date, amount, posted, xfer string
	req := &pb.ApplyPaymentRequest{}
	cmd := &cobra.Command{
		Use:     "apply OWNER_GUID",
		Short:   "Registra un pago y lo aplica a los documentos abiertos más antiguos",
		Example: "  gncctl payment apply 3f1c… --posted Activos:CxC --transfer Activos:Banco --amount 125.50",
		Args:    cobra.ExactArgs(1),
		RunE: func(_ *cobra.Command, args []string) error {
			var err error
			if req.Date, err = ParseDate(date); err != nil {
				return err
			}
			if req.Amount, err = ParseNumeric(amount); err != nil {
				return err
			}
			req.OwnerGuid = args[0]
			req.PostedAccount = ParseAccountRef(posted)
			req.TransferAccount = ParseAccountRef(xfer)
			return run(o, func(ctx context.Context, c *client) (*pb.PaymentResult, error) {
				return c.business.ApplyPayment(ctx, req)
			}, func(w *tabwriter.Writer, r *pb.PaymentResult) {
				row(w, "owner balance:", FormatNumeric(r.OwnerBalance))
				if r.Transaction != nil {
					row(w)
					txTable(w, r.Transaction)
				}
			})
		},
	}
	f := cmd.Flags()
	f.StringVar(&posted, "posted", "", "cuenta A/R o A/P")
	f.StringVar(&xfer, "transfer", "", "cuenta de banco o caja")
	f.StringVar(&amount, "amount", "", "importe exacto (> 0)")
	f.StringVarP(&date, "date", "d", "", "fecha YYYY-MM-DD (por defecto hoy)")
	f.StringVar(&req.Memo, "memo", "", "memo")
	f.StringVar(&req.Num, "num", "", "número o referencia")
	_ = cmd.MarkFlagRequired("posted")
	_ = cmd.MarkFlagRequired("transfer")
	_ = cmd.MarkFlagRequired("amount")
	return cmd
}
