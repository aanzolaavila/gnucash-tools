# ADR 0005 — Aplicar en el API las condiciones de la GUI de GnuCash

- **Estado:** aceptado
- **Fecha:** 2026-12-28
- **Complementa:** [ADR 0001](0001-daemon-grpc-sobre-libgnucash.md), que decidió
  replicar las reglas de la GUI en una capa de validación, pero solo listó las
  de la v1
- **Fuente:** código de la GUI de GnuCash 5.14, el mismo tarball que fija
  `nix/libgnucash.nix`

## Contexto

Muchas condiciones de GnuCash no están en `libgnucash`, sino en los diálogos y
en el registro. El motor acepta lo que la GUI impediría, y a veces el resultado
es peor que un error:

- redondea en silencio un importe que no cabe en la fracción mínima de la cuenta;
- si una factura tiene una línea en otra moneda, `gncInvoicePostToAccount`
  retorna con la transacción y el lote a medio crear;
- reemplaza sin avisar el precio que ya hubiera ese día.

Otras veces el API era más estricto que la GUI: solo admitía cuentas de ingreso
o de gasto en las líneas de factura.

La GUI tiene dos clases de condiciones, y un servidor sin usuario delante no
puede tratarlas igual: **errores**, que impiden seguir, y **confirmaciones**,
que preguntan "¿está seguro?".

## Decisión

Comparar cada escritura del API con el diálogo equivalente y replicar sus
condiciones en el crate `gnucash`, antes de tocar el motor. Así valen para
cualquier cliente.

- **Un error de la GUI es un error del API.**
- **Una confirmación se rechaza por defecto**, como si el usuario respondiera
  "no". Si aceptarla tiene un uso legítimo, la petición lleva un campo booleano
  que la da por confirmada. Si basta con corregir los datos, no hay campo.
- **Un límite de un control de la GUI también es una condición.** Al abrir el
  objeto, el control recortaría un valor mayor y al guardar se perdería.

### Condiciones que se agregan

| # | Condición | Origen en la GUI | Error |
|---|---|---|---|
| G1 | No se crean cuentas del tipo obsoleto `CURRENCY` | `dialog-account.c`, `xaccAccountTypesValid` | `INVALID_ARGUMENT` |
| G2 | Las cuentas `STOCK` y `MUTUAL` llevan un valor; `TRADING`, cualquier commodity; las demás, una moneda | `gnc_account_commodity_from_type` | `INVALID_ARGUMENT` |
| G3 | La fecha de una transacción, factura publicada o pago está entre 1400 y 9999 | `gnc_gdate_in_valid_range` | `INVALID_ARGUMENT` |
| G4 | El importe cabe exacto en la fracción mínima **de la cuenta**, que puede no ser la del commodity | `check_imbalance_fraction` (registro) | `INVALID_ARGUMENT` |
| G5 | Una línea de factura no usa cuentas A/R, A/P, banco, efectivo, patrimonio ni trading; ni gastos (cliente) o ingresos (proveedor). **Se admiten** activos, pasivos y tarjetas | `skip_expense_acct_cb`, `skip_income_acct_cb` | `INVALID_ARGUMENT` |
| G6 | La cuenta de la línea está en la moneda de la factura. Al publicar se revisan otra vez las líneas y los impuestos, porque pudieron crearse en la GUI | `gnc_invoice_post` | `INVALID_ARGUMENT`; al publicar, `FAILED_PRECONDITION` |
| G7 | Una programada con `auto_create` no mezcla commodities | `gnc_sxed_check_autocreate` | `INVALID_ARGUMENT` |
| G8 | Límites: 1000 ocurrencias; cada 731 días, 100 semanas o meses, u 8 años; presupuestos de 60 periodos y multiplicador 250 | `dialog-sx.glade`, `gnc-frequency.glade`, `gnc-plugin-page-budget.glade`, `gnc-recurrence.glade` | `INVALID_ARGUMENT` |
| G9 | Un split sin cantidad no entra a un lote, salvo en A/R y A/P | `gnc_split_viewer_fill` (visor de lotes) | `FAILED_PRECONDITION` |

| # | Confirmación | Origen en la GUI | Sin confirmar | Cómo se confirma |
|---|---|---|---|---|
| C1 | Quitarle el estado "y" a un split | `gnc_split_register_recn_cell_confirm` | `FAILED_PRECONDITION` | `SetReconcileStateRequest.confirm_unreconcile` |
| C2 | Reemplazar el precio de ese día para el par, en cualquier sentido | `pedit_dialog_replace_found_price` | `ALREADY_EXISTS` | `AddPriceRequest.replace_existing` |
| C3 | Repetir el nombre de una programada | `gnc_sxed_check_names` | `ALREADY_EXISTS` | No hay: usar otro nombre |
| C4 | Crear una programada que nunca ocurriría | `gnc_sxed_check_endpoint` | `INVALID_ARGUMENT` | No hay: corregir las fechas |

### Condiciones que ya se cumplían

- **Cuentas:** nombre obligatorio y único entre hermanas, tipo compatible con el
  padre y sin splits en cuentas placeholder.
- **Transacciones:** cuadradas; con importe en la cuenta si su commodity es
  otro; no se tocan las de solo lectura ni las anteriores al umbral del libro.
- **Lotes:** el split de publicación de una factura no sale de su lote, porque
  su transacción es de solo lectura.
- **Negocios:** nombre obligatorio, factura con al menos una línea, cuenta A/R o
  A/P en la moneda del dueño y transferencia que no sea A/R ni A/P.

### Donde el API sigue siendo más estricto

La GUI permite estos casos; el API los rechaza a propósito y no cambia:

- borrar una transacción con splits conciliados (la GUI pregunta);
- guardar una transacción o una programada descuadrada (la GUI ofrece ajustarla);
- pagar desde una cuenta en otra moneda, o publicar una factura que necesita un
  tipo de cambio (el contrato no tiene dónde indicarlo);
- vencimiento anterior a la publicación, id de cliente, proveedor o factura
  repetido, y presupuesto sin nombre.

### Fuera de alcance

- **Condiciones de operaciones que el API no ofrece:** editar o borrar cuentas,
  límites de saldo, descuentos, impuestos, créditos y despublicar facturas.
- **Efectos que no son condiciones:** el registro guarda como precio el tipo de
  cambio de una transacción en varias monedas; el API no.
- **Estado "f" (congelado):** se mantiene en el contrato.

## Verificación

- `crates/gnucash/tests/gui_rules.rs`: al menos un test por condición, con su
  número en el nombre, contra libros SQLite reales. Cubren el rechazo, los
  bordes que sí se admiten y que lo rechazado no deja nada en el archivo.
- Lo que solo se configura en la GUI (una acción, la fracción mínima de una
  cuenta, una línea en otra moneda) se escribe en el SQLite entre operaciones.
- Al escribir los tests se desactivaron las condiciones para comprobar que cada
  test falla sin la suya.
- `examples/python/smoke_test.py` prueba C1 y C2 por gRPC.

## Consecuencias

- **+** Lo que el API escribe es lo que la GUI habría permitido escribir, y al
  abrirlo en la GUI no cambia.
- **+** Se corrigen dos fallos silenciosos: importes redondeados y facturas
  publicadas a medias.
- **−** **Cambia el comportamiento para clientes actuales.** Quien reemplazaba
  precios o desconciliaba splits recibe un error hasta que envíe el campo nuevo
  (en `gncctl`, `--replace` y `--unreconcile`). Los campos son aditivos: el
  contrato sigue siendo compatible en el formato.
- **−** Las condiciones son una copia. Al actualizar GnuCash hay que volver a
  comparar las funciones citadas en las tablas.
