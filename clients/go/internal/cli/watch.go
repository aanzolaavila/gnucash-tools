package cli

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/signal"
	"strings"

	"github.com/spf13/cobra"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/encoding/protojson"

	pb "gnucash-api/clients/go/gen/gnucash/v1"
)

func watchCmd(o *opts) *cobra.Command {
	req := &pb.WatchEventsRequest{}
	cmd := &cobra.Command{
		Use:   "watch",
		Short: "Imprime en vivo los eventos del motor (EventService) hasta Ctrl-C",
		Example: `  gncctl watch
  gncctl watch --type Trans --type Account -o json`,
		Args: cobra.NoArgs,
		RunE: func(_ *cobra.Command, _ []string) error {
			if o.output != "table" && o.output != "json" {
				return errors.New("--output debe ser table o json")
			}
			conn, err := grpc.NewClient(o.server, grpc.WithTransportCredentials(insecure.NewCredentials()))
			if err != nil {
				return err
			}
			defer conn.Close()
			// Sin timeout: el stream dura hasta Ctrl-C o hasta que el servidor lo cierre.
			ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
			defer stop()
			stream, err := pb.NewEventServiceClient(conn).WatchEvents(ctx, req)
			if err != nil {
				return err
			}
			for {
				ev, err := stream.Recv()
				if errors.Is(err, io.EOF) || status.Code(err) == codes.Canceled {
					return nil
				}
				if err != nil {
					return err
				}
				if o.output == "json" {
					b, err := protojson.Marshal(ev)
					if err != nil {
						return err
					}
					fmt.Println(string(b))
					continue
				}
				fmt.Println(FormatEvent(ev))
			}
		},
	}
	cmd.Flags().StringSliceVarP(&req.EntityTypes, "type", "t", nil, "tipo de entidad a recibir (Trans, Account, Split, Price…); repetible")
	return cmd
}

// FormatEvent da una línea por evento: "create  Trans    <guid>".
func FormatEvent(ev *pb.Event) string {
	kind := strings.ToLower(strings.TrimPrefix(ev.Type.String(), "EVENT_TYPE_"))
	return fmt.Sprintf("%-8s %-10s %s", kind, ev.EntityType, ev.Guid)
}
