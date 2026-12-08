# A descriptor that forgot its `package` attribute: the module must refuse it by name.
{ }:
{
  meta = {
    id = "broken";
    version = "1.0.0";
  };
}
